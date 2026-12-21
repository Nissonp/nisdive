use std::fs::{self, File};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use fs2::FileExt;
use nisdive_overlay::{plan_overlay, GuideInput, GuideOverlay, Mark, MockOverlay, ScreenRect};
use nisdive_perception::{action_context, CaptureTarget, ForegroundHint, HostDesktop, Observation};
use nisdive_planner::load_planner_config;
use nisdive_planner::{open_home_store, Planner, PlannerConfig, SocketTransport, Turn};
use nisdive_schema::{ActionContext, DesktopAction, LaneId, PolicyRequest, PolicyResponse};
use nisdive_shell_core::{
    load_config, policy_spawn_plan, policyd_next_to, save_config, DesktopSnap, Effect,
    OverlayTarget, ShellConfig, ShellState, Step, VoiceIngress,
};
use nisdive_skills::{list_skills, load_skill, save_skill};
use nisdive_voice::{
    clip_speech, encode_wav, finish_capture, load_voice_config, transcribe_clip, HttpSpeaker,
    MicOutcome, Microphone, MockMicrophone, MockSpeaker, MockTranscriber, Speaker, Transcriber,
    TtsKind, Vad, VadConfig, VadEvent, VoiceConfig, VoiceError, WhisperTranscriber,
    SILENCE_FLOOR,
};

/// Quiet gap after NisDive stops talking before hands-free listens again, so
/// the tail of its own voice and the room echo are never heard as a command.
const SPEECH_COOLDOWN: std::time::Duration = std::time::Duration::from_millis(350);
/// How often hands-free checks whether Windows switched the default microphone.
const DEVICE_CHECK: std::time::Duration = std::time::Duration::from_secs(2);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HandsFreeStatus {
    Off,
    Listening,
    Hearing,
    Thinking,
    Speaking,
}

impl HandsFreeStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Hands-free is off",
            Self::Listening => "Listening…",
            Self::Hearing => "Hearing you…",
            Self::Thinking => "Thinking…",
            Self::Speaking => "Speaking (microphone paused)",
        }
    }
}

struct HandsFree {
    monitoring: bool,
    vad: Vad,
    resume_after: Option<std::time::Instant>,
    pending: Option<Vec<u8>>,
    device: Option<String>,
    device_checked: std::time::Instant,
    status: HandsFreeStatus,
}

impl HandsFree {
    fn new(cfg: VadConfig) -> Self {
        Self {
            monitoring: false,
            vad: Vad::new(cfg),
            resume_after: None,
            pending: None,
            device: None,
            device_checked: std::time::Instant::now(),
            status: HandsFreeStatus::Off,
        }
    }
}

const PROXY_VARS: &[&str] = &[
    "http_proxy",
    "https_proxy",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "ALL_PROXY",
    "all_proxy",
    "ftp_proxy",
    "FTP_PROXY",
    "socks_proxy",
    "SOCKS_PROXY",
];

pub struct Outcome {
    pub text: String,
    pub confirmation_code: Option<String>,
    pub quit: bool,
    /// What NisDive said out loud for this result (empty when nothing).
    pub spoken: String,
}

pub struct Session {
    pub state: ShellState,
    client: PolicyClient,
    config_path: PathBuf,
    home: PathBuf,
    saved: ShellConfig,
    world: HostDesktop,
    planner: Option<PlannerConfig>,
    transcriber: Box<dyn Transcriber>,
    speaker: Box<dyn Speaker>,
    mic: Box<dyn Microphone>,
    overlay: Box<dyn GuideOverlay>,
    blocked: Vec<ScreenRect>,
    capture_blocked: bool,
    guide_marks: Vec<Mark>,
    show_numbers: bool,
    listen_started: Option<std::time::Instant>,
    /// Set when Ctrl+Shift+Space was tapped instead of held: keep listening
    /// until the next press ends it.
    tap_latched: bool,
    hands_free: HandsFree,
    silence_floor: f32,
    /// Sentence to say out loud for the current command (a planner reply).
    say: Option<String>,
    /// Recent exchanges, so a follow-up question has context.
    history: Vec<Turn>,
    _lock: File,
}

impl Session {
    pub fn open(home: PathBuf) -> Result<Self, String> {
        fs::create_dir_all(&home)
            .map_err(|err| format!("Could not create {}: {err}", home.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&home, fs::Permissions::from_mode(0o700));
        }
        let lock_path = home.join("instance.lock");
        let lock =
            File::create(&lock_path).map_err(|err| format!("Could not lock NisDive: {err}"))?;
        lock.try_lock_exclusive()
            .map_err(|_| "NisDive is already running.".to_string())?;

        let config_path = home.join("config.json");
        let existed = config_path.exists();
        let config = load_config(&config_path)?;
        if !existed {
            save_config(&config_path, &config)?;
        }
        let client = PolicyClient::spawn(&home, config.active_lane)?;
        let planner = load_planner_config(&home.join("planner.json"))?;
        let voice = load_voice_config(&home.join("voice.json"))?;
        let (transcriber, speaker, mic) = voice_backends(voice.as_ref());
        let mut vad = VadConfig::default();
        let mut silence_floor = SILENCE_FLOOR;
        if let Some(item) = voice.as_ref() {
            if item.silence_floor > 0 {
                silence_floor = item.silence_floor as f32;
                vad.floor = silence_floor;
            }
            if item.end_silence_ms > 0 {
                vad.end_silence_ms = item.end_silence_ms.max(400);
            }
        }
        let mut state = ShellState::new(config.active_lane, config.show_hotkey.clone());
        state.set_planner_armed(planner.is_some());
        state.handsfree = config.hands_free;
        let world = HostDesktop::system();
        Ok(Self {
            state,
            client,
            config_path,
            home,
            saved: config,
            world,
            planner,
            transcriber,
            speaker,
            mic,
            overlay: platform_overlay(),
            blocked: Vec::new(),
            capture_blocked: false,
            guide_marks: Vec::new(),
            show_numbers: false,
            listen_started: None,
            tap_latched: false,
            hands_free: HandsFree::new(vad),
            silence_floor,
            say: None,
            history: Vec::new(),
            _lock: lock,
        })
    }

    pub fn command(&mut self, line: &str) -> Outcome {
        let bare_ptt = line.trim().eq_ignore_ascii_case("ptt");
        if self.state.listening && !bare_ptt {
            self.mic.cancel();
            self.state.listening = false;
            self.speaker.stop();
        }
        self.refresh_desktop();
        let step = self.state.on_command(line);
        let mut outcome = self.drive(step);
        self.sync_guide(line);
        outcome.spoken = self.speak_reply(&outcome.text);
        outcome
    }

    pub fn talk_down(&mut self) -> Outcome {
        if self.state.listening && self.tap_latched {
            // Second tap after a quick tap: this press ends the recording.
            self.tap_latched = false;
            self.speaker.stop();
            let mut outcome = self.finish_listen(false);
            outcome.spoken = self.speak_reply(&outcome.text);
            return outcome;
        }
        let mut outcome = self.begin_listen();
        outcome.spoken = self.speak_reply(&outcome.text);
        outcome
    }

    pub fn talk_up(&mut self) -> Outcome {
        if !self.state.listening {
            return self.pack(String::new(), None, false);
        }
        if self.tap_latched {
            // Already waiting for the next tap.
            return self.pack(String::new(), None, false);
        }
        let held = self
            .listen_started
            .map(|started| started.elapsed())
            .unwrap_or_default();
        if held < std::time::Duration::from_millis(600) {
            // A quick tap starts listening and keeps going, like the Talk button.
            self.tap_latched = true;
            return self.pack(String::new(), None, false);
        }
        self.listen_started = None;
        self.speaker.stop();
        let mut outcome = self.finish_listen(false);
        outcome.spoken = self.speak_reply(&outcome.text);
        outcome
    }

    pub fn talk_toggle(&mut self) -> Outcome {
        let mut outcome = if self.state.listening {
            self.speaker.stop();
            self.finish_listen(false)
        } else {
            self.begin_listen()
        };
        outcome.spoken = self.speak_reply(&outcome.text);
        outcome
    }

    pub fn token(&mut self, token: &str) -> Outcome {
        let step = self.state.on_keyboard_token(token);
        self.drive(step)
    }

    pub fn escape(&mut self) -> Outcome {
        self.speaker.stop();
        if self.state.listening {
            self.mic.cancel();
            self.state.listening = false;
        }
        // Esc is the kill switch: it also ends hands-free listening.
        self.state.handsfree = false;
        self.stop_hands_free();
        self.listen_started = None;
        self.tap_latched = false;
        self.state.guide = false;
        self.show_numbers = false;
        self.guide_marks.clear();
        self.overlay.clear();
        let step = self.state.on_escape();
        self.drive(step)
    }

    pub fn toggle(&mut self) -> Outcome {
        let step = self.state.on_toggle();
        self.drive(step)
    }

    fn drive(&mut self, step: Step) -> Outcome {
        let Step {
            generation,
            message,
            pending_token,
            effect,
            hide_bar,
            quit,
            hotkey,
        } = step;
        match effect {
            Effect::Plan(goal) => self.plan_goal(goal, message),
            Effect::KeyStatus => self.report_keys(message),
            Effect::Sequence(actions) => self.run_actions(actions, message, false),
            Effect::SkillList => self.list_skill_names(message),
            Effect::SkillSave { name, actions } => self.store_skill(name, actions, message),
            Effect::SkillRun(name) => self.run_saved_skill(name, message),
            Effect::PushToTalk(transcript) => self.push_to_talk(transcript, message),
            effect => self.finish(Step {
                generation,
                message,
                pending_token,
                effect,
                hide_bar,
                quit,
                hotkey,
            }),
        }
    }

    fn finish(&mut self, step: Step) -> Outcome {
        let mut text = step.message.unwrap_or_default();
        let mut code = step.pending_token;
        let mut quit = step.quit;
        let generation = step.generation;
        if let Effect::Request(request) = step.effect {
            match self.client.exchange(&request) {
                Ok(response) => {
                    let next = self.state.on_response(response, generation);
                    absorb(&mut text, &mut code, &mut quit, next);
                }
                Err(err) => {
                    let next = self.state.on_client_error(&err, generation);
                    absorb(&mut text, &mut code, &mut quit, next);
                }
            }
        }
        self.pack(text, code, quit)
    }

    fn plan_goal(&mut self, goal: String, preface: Option<String>) -> Outcome {
        let observed = self.world.observe(CaptureTarget::Desktop);
        let mut lines = Vec::new();
        if let Some(text) = preface {
            if !text.is_empty() {
                lines.push(text);
            }
        }
        let view = match observed {
            Ok(Observation::Blocked { rule_id }) => {
                self.state.working = false;
                lines.push(format!(
                    "Never-capture blocked observation ({rule_id}). No image was sent to a planner."
                ));
                return self.pack(lines.join("\n"), None, false);
            }
            Ok(Observation::Ready(view)) => view,
            Err(err) => {
                self.state.working = false;
                lines.push(format!("NisDive could not read the screen ({err})."));
                return self.pack(lines.join("\n"), None, false);
            }
        };
        lines.push(format!(
            "Observed and redacted the screen ({}x{}, redacted regions: {}).",
            view.width,
            view.height,
            view.redacted_rects.len()
        ));
        let Some(config) = self.planner.clone() else {
            self.state.working = false;
            lines.push("no model is called".into());
            return self.pack(lines.join("\n"), None, false);
        };
        let api_key = match self.saved_key(config.key_ref.as_deref()) {
            Ok(key) => key,
            Err(message) => {
                self.state.working = false;
                lines.push(message);
                return self.pack(lines.join("\n"), None, false);
            }
        };
        let transport = SocketTransport {
            allow_public: !config.local_only,
        };
        let mut planner = match Planner::new(config, api_key, transport) {
            Ok(planner) => planner,
            Err(err) => {
                self.state.working = false;
                lines.push(err.to_string());
                return self.pack(lines.join("\n"), None, false);
            }
        };
        let output = match planner.plan_reply(&goal, &view, &self.history) {
            Ok(output) => output,
            Err(err) => {
                self.state.working = false;
                lines.push(format!("NisDive could not plan that: {err}."));
                return self.pack(lines.join("\n"), None, false);
            }
        };
        let reply = output.reply;
        let actions = output.actions;
        if !reply.is_empty() {
            self.remember_turn(&goal, &reply);
        }
        if actions.is_empty() && !reply.is_empty() {
            self.state.working = false;
            lines.push(format!("NisDive: {reply}"));
            lines.push("No desktop action was needed.".into());
            self.say = Some(reply);
            return self.pack(lines.join("\n"), None, false);
        }
        if !reply.is_empty() {
            lines.push(format!("NisDive: {reply}"));
            self.say = Some(reply);
        }
        if actions.is_empty() {
            self.state.working = false;
            lines.push("The planner returned no actions.".into());
            lines.push(verify_line(
                &view,
                &self.world.observe(CaptureTarget::Desktop),
            ));
            lines.push("audit: nothing new was authorized.".into());
            return self.pack(lines.join("\n"), None, false);
        }
        lines.push(format!("Planned {} action(s).", actions.len()));
        let mut code = None;
        let mut quit = false;
        for action in actions {
            let (process, title, control, named) = action_context(&view, &action);
            let step = self.state.propose_action(
                action,
                ActionContext {
                    foreground_process: process,
                    window_title: title,
                    control_name: control,
                    target_named: named,
                },
            );
            let outcome = self.finish(step);
            if !outcome.text.is_empty() {
                lines.push(outcome.text);
            }
            if outcome.confirmation_code.is_some() {
                code = outcome.confirmation_code;
                lines.push(
                    "Stopped for a physical confirmation. Later actions were not sent.".into(),
                );
                break;
            }
            quit = outcome.quit;
            if quit {
                break;
            }
            if lines.last().is_some_and(|line| {
                line.contains("blocked")
                    || line.contains("Denied")
                    || line.contains("did not send")
                    || line.contains("no shell")
            }) {
                break;
            }
        }
        if !quit && code.is_none() {
            lines.push(verify_line(
                &view,
                &self.world.observe(CaptureTarget::Desktop),
            ));
            lines
                .push("audit: the policy process appended the decision to this lane's log.".into());
        }
        self.state.working = false;
        self.pack(lines.join("\n"), code, quit)
    }

    fn report_keys(&mut self, preface: Option<String>) -> Outcome {
        let mut lines = Vec::new();
        if let Some(text) = preface {
            if !text.is_empty() {
                lines.push(text);
            }
        }
        match open_home_store(&self.home) {
            Ok(mut store) => match store.names() {
                Ok(names) if names.is_empty() => lines.push("No model keys are saved.".into()),
                Ok(names) => lines.push(format!("Saved model key names: {}.", names.join(", "))),
                Err(_) => lines.push("The key store could not be unsealed.".into()),
            },
            Err(_) => lines.push("The key store could not be unsealed.".into()),
        }
        self.pack(lines.join("\n"), None, false)
    }

    fn saved_key(&self, name: Option<&str>) -> Result<Option<String>, String> {
        let Some(name) = name else {
            return Ok(None);
        };
        let mut store = open_home_store(&self.home)
            .map_err(|_| "The key store could not be opened.".to_string())?;
        store
            .load(name)
            .map_err(|_| "The saved model key could not be unsealed.".to_string())
    }

    fn refresh_desktop(&mut self) {
        let mut snap = snap_from_hint(self.world.foreground());
        match self.world.observe(CaptureTarget::Desktop) {
            Ok(Observation::Blocked { rule_id }) => {
                snap.blocked_rule = Some(rule_id);
                self.capture_blocked = true;
                self.blocked.clear();
                self.state.set_overlays(Vec::new());
            }
            Ok(Observation::Ready(view)) => {
                self.capture_blocked = false;
                if snap.blocked_rule.is_none() {
                    snap.process = view.foreground_process.clone();
                    snap.title = view.foreground_title.clone();
                }
                self.blocked = view
                    .redacted_rects
                    .iter()
                    .map(|rect| ScreenRect::new(rect.x, rect.y, rect.width, rect.height))
                    .collect();
                if snap.blocked_rule.is_some() {
                    self.blocked.push(ScreenRect::new(
                        snap.region_x,
                        snap.region_y,
                        snap.width,
                        snap.height,
                    ));
                }
                let overlays = view
                    .elements
                    .iter()
                    .map(|element| OverlayTarget {
                        id: element.overlay_id,
                        name: element.name.clone(),
                        x: element.bounds.x,
                        y: element.bounds.y,
                        width: element.bounds.width,
                        height: element.bounds.height,
                    })
                    .collect();
                self.state.set_overlays(overlays);
            }
            Err(_) => {}
        }
        self.state.set_desktop(snap);
    }

    fn run_actions(
        &mut self,
        actions: Vec<DesktopAction>,
        preface: Option<String>,
        from_skill: bool,
    ) -> Outcome {
        let mut lines = Vec::new();
        if let Some(text) = preface {
            if !text.is_empty() {
                lines.push(text);
            }
        }
        if from_skill {
            lines.push("Running a saved skill. No model is called.".into());
        }
        if actions.iter().all(is_chrome) {
            self.guide_marks = actions.iter().filter_map(mark_from_action).collect();
        }
        let mut code = None;
        let mut quit = false;
        for action in actions {
            let context = self.state.desktop_context();
            let step = self.state.propose_action(action, context);
            let outcome = self.finish(step);
            if !outcome.text.is_empty() {
                lines.push(outcome.text);
            }
            if outcome.confirmation_code.is_some() {
                code = outcome.confirmation_code;
                lines
                    .push("Stopped for a physical confirmation. Later steps were not sent.".into());
                break;
            }
            quit = outcome.quit;
            if quit {
                break;
            }
            if lines.last().is_some_and(|line| {
                line.contains("blocked")
                    || line.contains("Denied")
                    || line.contains("did not send")
                    || line.contains("no shell")
            }) {
                break;
            }
        }
        self.state.working = false;
        self.pack(lines.join("\n"), code, quit)
    }

    fn list_skill_names(&mut self, preface: Option<String>) -> Outcome {
        let mut lines = Vec::new();
        if let Some(text) = preface.filter(|text| !text.is_empty()) {
            lines.push(text);
        }
        match list_skills(&self.home, self.state.lane) {
            Ok(names) if names.is_empty() => lines.push("No saved skills in this lane.".into()),
            Ok(names) => lines.push(format!("Saved skills: {}.", names.join(", "))),
            Err(err) => lines.push(err),
        }
        lines.push("No model is called.".into());
        self.pack(lines.join("\n"), None, false)
    }

    fn store_skill(
        &mut self,
        name: String,
        actions: Vec<DesktopAction>,
        preface: Option<String>,
    ) -> Outcome {
        let mut lines = Vec::new();
        if let Some(text) = preface.filter(|text| !text.is_empty()) {
            lines.push(text);
        }
        match save_skill(&self.home, self.state.lane, &name, &actions) {
            Ok(()) => lines.push(format!(
                "Saved skill {name} in lane {}. No model was called.",
                self.state.lane.as_str()
            )),
            Err(err) => lines.push(err),
        }
        self.pack(lines.join("\n"), None, false)
    }

    fn run_saved_skill(&mut self, name: String, preface: Option<String>) -> Outcome {
        match load_skill(&self.home, self.state.lane, &name) {
            Ok(skill) => self.run_actions(skill.steps, preface, true),
            Err(err) => {
                let mut lines = Vec::new();
                if let Some(text) = preface.filter(|text| !text.is_empty()) {
                    lines.push(text);
                }
                lines.push(err);
                self.pack(lines.join("\n"), None, false)
            }
        }
    }

    fn push_to_talk(&mut self, transcript: String, preface: Option<String>) -> Outcome {
        self.speaker.stop();
        let mut outcome = if transcript.trim().is_empty() {
            if self.state.listening {
                self.finish_listen(false)
            } else {
                self.begin_listen()
            }
        } else {
            if self.state.listening {
                self.mic.cancel();
                self.state.listening = false;
            }
            let step = VoiceIngress::hear(&mut self.state, &transcript);
            self.drive(step)
        };
        if let Some(text) = preface.filter(|text| !text.is_empty()) {
            outcome.text = format!("{text}\n{}", outcome.text);
        }
        outcome
    }

    fn begin_listen(&mut self) -> Outcome {
        if !self.state.voice_enabled {
            return self.pack("Voice is off.".into(), None, false);
        }
        if self.state.listening {
            return self.pack(String::new(), None, false);
        }
        self.speaker.stop();
        // Push-to-talk takes the microphone from hands-free for one utterance.
        self.stop_hands_free();
        match self.mic.start() {
            Ok(()) => {
                self.state.listening = true;
                self.listen_started = Some(std::time::Instant::now());
                self.tap_latched = false;
                self.pack(
                    "Listening. Release Ctrl+Shift+Space, tap Talk again, or press Esc.".into(),
                    None,
                    false,
                )
            }
            Err(_) => self.pack("The microphone did not start.".into(), None, false),
        }
    }

    fn finish_listen(&mut self, cancel: bool) -> Outcome {
        self.state.listening = false;
        self.listen_started = None;
        self.tap_latched = false;
        match finish_capture(self.mic.as_mut(), self.transcriber.as_mut(), cancel) {
            Ok(MicOutcome::Cancelled) => self.pack("Microphone stopped.".into(), None, false),
            Ok(MicOutcome::Listening) => self.pack(String::new(), None, false),
            Ok(MicOutcome::Transcript(heard)) => self.act_on_speech(&heard),
            Err(VoiceError::Silence) => {
                self.say = Some("Sorry, I didn't catch that.".into());
                self.pack(
                    "NisDive did not hear any speech, so nothing was sent to Whisper.".into(),
                    None,
                    false,
                )
            }
            Err(_) => self.pack(
                "The local speech engine has no transcript.".into(),
                None,
                false,
            ),
        }
    }

    /// Run a transcript as a command. The log shows what was heard; the
    /// spoken reply is computed before the "You said" line is added.
    fn act_on_speech(&mut self, heard: &str) -> Outcome {
        self.refresh_desktop();
        let step = VoiceIngress::hear(&mut self.state, heard);
        let mut outcome = self.drive(step);
        self.sync_guide(heard);
        outcome.text = if outcome.text.is_empty() {
            format!("You said: \"{heard}\"")
        } else {
            format!("You said: \"{heard}\"\n{}", outcome.text)
        };
        outcome
    }

    fn remember_turn(&mut self, user: &str, reply: &str) {
        self.history.push(Turn {
            user: user.chars().take(300).collect(),
            reply: reply.chars().take(300).collect(),
        });
        if self.history.len() > 6 {
            self.history.remove(0);
        }
    }

    pub fn hands_free_on(&self) -> bool {
        self.state.handsfree
    }

    pub fn hands_free_status(&self) -> HandsFreeStatus {
        if !self.state.handsfree {
            HandsFreeStatus::Off
        } else {
            self.hands_free.status
        }
    }

    pub fn microphone_name(&self) -> Option<&str> {
        self.hands_free.device.as_deref()
    }

    fn stop_hands_free(&mut self) {
        if self.hands_free.monitoring {
            self.mic.cancel();
            self.hands_free.monitoring = false;
        }
        self.hands_free.vad.reset();
        self.hands_free.pending = None;
        self.hands_free.resume_after = None;
        self.hands_free.status = HandsFreeStatus::Off;
    }

    /// Hands-free loop step. The window calls this every frame.
    ///
    /// Listens on the current Windows default microphone, waits for a natural
    /// pause, transcribes locally, acts or answers, speaks, then listens again.
    /// The microphone is closed while NisDive speaks and for a short cooldown.
    pub fn hands_free_tick(&mut self) -> Option<Outcome> {
        use std::time::Instant;
        if !self.state.handsfree || !self.state.voice_enabled {
            if self.hands_free.monitoring || self.hands_free.status != HandsFreeStatus::Off {
                self.stop_hands_free();
            }
            return None;
        }
        if self.state.listening || self.state.pending.is_some() {
            // Push-to-talk owns the microphone, or a typed confirmation is waiting.
            if self.hands_free.monitoring {
                self.mic.cancel();
                self.hands_free.monitoring = false;
                self.hands_free.vad.reset();
            }
            return None;
        }
        if let Some(pcm) = self.hands_free.pending.take() {
            let wav = encode_wav(&pcm);
            let floor = self.silence_floor;
            return match transcribe_clip(&wav, self.transcriber.as_mut(), floor) {
                Ok(MicOutcome::Transcript(heard)) => {
                    let mut outcome = self.act_on_speech(&heard);
                    outcome.spoken = self.speak_reply(&outcome.text);
                    self.hands_free.status = HandsFreeStatus::Speaking;
                    self.hands_free.resume_after = Some(Instant::now() + SPEECH_COOLDOWN);
                    let _ = self.persist();
                    Some(outcome)
                }
                Ok(_) | Err(VoiceError::Silence) => {
                    // Background noise or a filler phrase: ignore it quietly.
                    self.hands_free.status = HandsFreeStatus::Listening;
                    None
                }
                Err(_) => {
                    self.hands_free.status = HandsFreeStatus::Listening;
                    Some(self.pack(
                        "Hands-free heard you, but the local speech engine did not answer.".into(),
                        None,
                        false,
                    ))
                }
            };
        }
        if self.speaker.busy() {
            if self.hands_free.monitoring {
                self.mic.cancel();
                self.hands_free.monitoring = false;
                self.hands_free.vad.reset();
            }
            self.hands_free.status = HandsFreeStatus::Speaking;
            self.hands_free.resume_after = Some(Instant::now() + SPEECH_COOLDOWN);
            return None;
        }
        if let Some(at) = self.hands_free.resume_after {
            if Instant::now() < at {
                return None;
            }
            self.hands_free.resume_after = None;
        }
        let mut note = None;
        if !self.hands_free.monitoring {
            match self.mic.start() {
                Ok(()) => {
                    self.hands_free.monitoring = true;
                    self.hands_free.vad.reset();
                    self.hands_free.status = HandsFreeStatus::Listening;
                    self.hands_free.device_checked = Instant::now();
                    let name = self.mic.device_name();
                    if name != self.hands_free.device {
                        if let Some(name) = name.as_deref() {
                            note = Some(format!("Hands-free microphone: {name}"));
                        }
                        self.hands_free.device = name;
                    }
                }
                Err(_) => {
                    self.state.handsfree = false;
                    self.stop_hands_free();
                    let _ = self.persist();
                    return Some(self.pack(
                        "Hands-free stopped: no microphone is available. Connect one and turn hands-free on again."
                            .into(),
                        None,
                        false,
                    ));
                }
            }
        } else if self.hands_free.device_checked.elapsed() >= DEVICE_CHECK
            && !self.hands_free.vad.busy()
        {
            self.hands_free.device_checked = Instant::now();
            let name = self.mic.device_name();
            if name.is_some() && name != self.hands_free.device {
                // Windows switched the default microphone (headset connected or
                // removed). Reopen on the new default next frame.
                self.mic.cancel();
                self.hands_free.monitoring = false;
                self.hands_free.vad.reset();
                return None;
            }
        }
        let pcm = self.mic.take_live();
        match self.hands_free.vad.push(&pcm) {
            VadEvent::SpeechStarted => self.hands_free.status = HandsFreeStatus::Hearing,
            VadEvent::Utterance(utterance) => {
                // Close the microphone while NisDive thinks and answers.
                self.mic.cancel();
                self.hands_free.monitoring = false;
                self.hands_free.pending = Some(utterance);
                self.hands_free.status = HandsFreeStatus::Thinking;
            }
            VadEvent::Quiet => {
                if !self.hands_free.vad.busy() {
                    self.hands_free.status = HandsFreeStatus::Listening;
                }
            }
        }
        note.map(|text| self.pack(text, None, false))
    }

    fn sync_guide(&mut self, line: &str) {
        let normalized = line.trim().to_ascii_lowercase();
        if normalized == "guide off" {
            self.show_numbers = false;
            self.guide_marks.clear();
        } else if self.state.guide || numbered_click(&normalized) {
            self.show_numbers = true;
        }
        let input = GuideInput {
            guide: self.state.guide,
            show_numbers: self.show_numbers,
            capture_blocked: self.capture_blocked,
            elements: self
                .state
                .overlay_targets()
                .iter()
                .map(|target| Mark::Tag {
                    id: target.id,
                    bounds: ScreenRect::new(target.x, target.y, target.width, target.height),
                })
                .collect(),
            chrome: self.guide_marks.clone(),
            blocked: self.blocked.clone(),
            monitors: Vec::new(),
        };
        match plan_overlay(&input) {
            Some(frame) => self.overlay.present(&frame),
            None => self.overlay.clear(),
        }
    }

    fn speak_reply(&mut self, text: &str) -> String {
        let concise = self.spoken_text(text);
        if !self.state.voice_enabled || self.state.muted {
            return String::new();
        }
        let mut spoken = concise;
        if let Some(token) = self
            .state
            .pending
            .as_ref()
            .map(|item| item.display_token.clone())
        {
            spoken = spoken.replace(&token, "code");
        }
        let spoken = clip_speech(&spoken);
        if spoken.is_empty() {
            return spoken;
        }
        let _ = self.speaker.speak(&spoken);
        spoken
    }

    /// What to say out loud. The log keeps every technical line; speech gets
    /// only the natural reply or a short confirmation.
    fn spoken_text(&mut self, text: &str) -> String {
        let say = self.say.take();
        let hint = self.state.speech_hint.take();
        spoken_summary(text, say.or(hint))
    }

    fn pack(&mut self, mut text: String, code: Option<String>, quit: bool) -> Outcome {
        if let Err(err) = self.persist() {
            if !text.is_empty() {
                text.push('\n');
            }
            text.push_str(&err);
        }
        Outcome {
            text,
            confirmation_code: code,
            quit,
            spoken: String::new(),
        }
    }

    fn persist(&mut self) -> Result<(), String> {
        let config = ShellConfig {
            v: 1,
            show_hotkey: self.state.hotkey.clone(),
            active_lane: self.state.lane,
            hands_free: self.state.handsfree,
        };
        if config != self.saved {
            save_config(&self.config_path, &config)?;
            self.saved = config;
        }
        Ok(())
    }
}

fn voice_backends(
    config: Option<&VoiceConfig>,
) -> (Box<dyn Transcriber>, Box<dyn Speaker>, Box<dyn Microphone>) {
    let local_only = config.map(|item| item.local_only).unwrap_or(true);
    let transcriber: Box<dyn Transcriber> = match config {
        Some(item) if !item.stt_url.trim().is_empty() => {
            Box::new(WhisperTranscriber::new(item.stt_url.clone(), local_only))
        }
        _ => default_transcriber(local_only),
    };
    let speaker: Box<dyn Speaker> = match config.map(|item| item.tts) {
        Some(TtsKind::Piper) | Some(TtsKind::Kokoro) => {
            let item = config.expect("tts kind came from a config");
            Box::new(
                HttpSpeaker::new(item.tts, item.tts_url.clone(), local_only)
                    .with_voice(&item.tts_voice),
            )
        }
        Some(TtsKind::Mock) => Box::new(MockSpeaker::default()),
        _ => platform_speaker(),
    };
    (transcriber, speaker, platform_mic())
}

fn default_transcriber(local_only: bool) -> Box<dyn Transcriber> {
    #[cfg(windows)]
    {
        Box::new(WhisperTranscriber::new("http://127.0.0.1:8080", local_only))
    }
    #[cfg(not(windows))]
    {
        let _ = local_only;
        Box::new(MockTranscriber::default())
    }
}

fn platform_mic() -> Box<dyn Microphone> {
    #[cfg(windows)]
    {
        Box::new(nisdive_voice::WaveMicrophone::new())
    }
    #[cfg(not(windows))]
    {
        Box::new(MockMicrophone::default())
    }
}

fn platform_overlay() -> Box<dyn GuideOverlay> {
    #[cfg(windows)]
    {
        Box::new(nisdive_overlay::WindowsOverlay::new())
    }
    #[cfg(not(windows))]
    {
        Box::new(MockOverlay::default())
    }
}

fn is_chrome(action: &DesktopAction) -> bool {
    matches!(
        action,
        DesktopAction::Label { .. } | DesktopAction::Box { .. } | DesktopAction::Line { .. }
    )
}

fn mark_from_action(action: &DesktopAction) -> Option<Mark> {
    match action {
        DesktopAction::Label { x, y, text } => Some(Mark::Label {
            x: *x,
            y: *y,
            text: text.clone(),
        }),
        DesktopAction::Box {
            x,
            y,
            width,
            height,
        } => Some(Mark::Box {
            bounds: ScreenRect::new(*x, *y, *width, *height),
        }),
        DesktopAction::Line { x1, y1, x2, y2 } => Some(Mark::Line {
            x1: *x1,
            y1: *y1,
            x2: *x2,
            y2: *y2,
        }),
        _ => None,
    }
}

fn numbered_click(normalized: &str) -> bool {
    let Some(rest) = normalized.strip_prefix("click ") else {
        return false;
    };
    !rest.is_empty() && rest.chars().all(|ch| ch.is_ascii_digit())
}

fn platform_speaker() -> Box<dyn Speaker> {
    #[cfg(windows)]
    {
        Box::new(nisdive_voice::WindowsSpeaker::new())
    }
    #[cfg(not(windows))]
    {
        Box::new(MockSpeaker::default())
    }
}

/// Lines that belong in the log but should not be read out loud.
fn technical_line(line: &str) -> bool {
    const PREFIXES: &[&str] = &[
        "Observed and redacted",
        "Planned ",
        "audit:",
        "verified:",
        "Allowed (",
        "Confirmed.",
        "You said:",
        "NisDive:",
        "Listening.",
        "No desktop action was needed.",
        "The planner returned no actions.",
        "Recorded.",
        "phase:",
        "lane:",
        "kill switch:",
        "policy epoch:",
        "pending approval:",
        "audit entries:",
        "network seal:",
        "dispatch:",
        "hotkey:",
        "Hands-free microphone:",
    ];
    let trimmed = line.trim();
    trimmed.is_empty() || PREFIXES.iter().any(|prefix| trimmed.starts_with(prefix))
}

fn failed_line(line: &str) -> bool {
    [
        "Denied",
        "blocked",
        "aborted",
        "did not send",
        "could not",
        "did not answer",
        "not allowed",
        "Stopped for",
        "no shell",
    ]
    .iter()
    .any(|word| line.contains(word))
}

/// Concise spoken form of a command result.
pub(crate) fn spoken_summary(text: &str, preferred: Option<String>) -> String {
    if text.contains("Physical confirmation required") {
        return "That needs your confirmation. Type the code shown in NisDive.".into();
    }
    if text.lines().next() == Some("NisDive") && text.contains("kill switch: armed") {
        return "NisDive is ready.".into();
    }
    let failures: Vec<&str> = text
        .lines()
        .filter(|line| !technical_line(line) && failed_line(line))
        .collect();
    if !failures.is_empty() {
        return clip_sentences(&failures.join(" "), 240);
    }
    if let Some(preferred) = preferred.filter(|line| !line.trim().is_empty()) {
        return clip_sentences(&preferred, 400);
    }
    let rest: Vec<&str> = text.lines().filter(|line| !technical_line(line)).collect();
    if rest.is_empty() {
        if text.contains("performed the action") {
            return "Done.".into();
        }
        return String::new();
    }
    clip_sentences(&rest.join(" "), 240)
}

fn clip_sentences(text: &str, max: usize) -> String {
    let text = text.trim();
    if text.chars().count() <= max {
        return text.to_string();
    }
    let cut: String = text.chars().take(max).collect();
    match cut.rfind(['.', '!', '?']) {
        Some(end) if end > 20 => cut[..=end].to_string(),
        _ => cut,
    }
}

fn snap_from_hint(hint: ForegroundHint) -> DesktopSnap {
    DesktopSnap {
        process: hint.process,
        title: hint.title,
        control_name: hint.control_name,
        target_named: hint.target_named,
        x: hint.x,
        y: hint.y,
        region_x: hint.region_x,
        region_y: hint.region_y,
        width: hint.width,
        height: hint.height,
        blocked_rule: hint.blocked_rule,
    }
}

fn verify_line(
    before: &nisdive_perception::PlannerView,
    after: &Result<Observation, String>,
) -> String {
    match after {
        Ok(Observation::Ready(next)) if next.fingerprint != before.fingerprint => {
            "verified: the redacted screen changed".into()
        }
        Ok(Observation::Ready(_)) => "verified: the redacted screen did not change".into(),
        Ok(Observation::Blocked { .. }) => "verified: the follow-up capture was blocked".into(),
        Err(_) => "verified: the follow-up capture failed".into(),
    }
}

fn absorb(text: &mut String, code: &mut Option<String>, quit: &mut bool, step: Step) {
    if let Some(message) = step.message {
        *text = message;
    }
    if step.pending_token.is_some() {
        *code = step.pending_token;
    }
    *quit = *quit || step.quit;
}

struct PolicyClient {
    child: Child,
    stdin: std::process::ChildStdin,
    stdout: BufReader<std::process::ChildStdout>,
}

impl PolicyClient {
    fn spawn(home: &Path, lane: LaneId) -> Result<Self, String> {
        let current = std::env::current_exe()
            .map_err(|err| format!("Could not find the NisDive executable: {err}"))?;
        let program = policyd_next_to(&current);
        if !program.exists() {
            return Err(format!(
                "NisDive could not find the policy process at {}. Build the workspace so nisdive-policyd sits beside nisdive.",
                program.display()
            ));
        }
        let plan = policy_spawn_plan(program, home, lane);
        let mut command = Command::new(&plan.program);
        #[cfg(windows)]
        {
            // Do not open a console window for the policy process.
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        command
            .args(&plan.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for name in PROXY_VARS {
            command.env_remove(name);
        }
        let mut child = command.spawn().map_err(|err| {
            format!(
                "Could not start the policy process {}: {err}",
                plan.program.display()
            )
        })?;
        if let Some(stderr) = child.stderr.take() {
            std::thread::spawn(move || {
                let reader = BufReader::new(stderr);
                for line in reader.lines() {
                    match line {
                        Ok(line) => eprintln!("nisdive-policyd: {line}"),
                        Err(_) => break,
                    }
                }
            });
        }
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| "Policy process stdin is closed.".to_string())?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "Policy process stdout is closed.".to_string())?;
        Ok(Self {
            child,
            stdin,
            stdout: BufReader::new(stdout),
        })
    }

    fn exchange(&mut self, request: &PolicyRequest) -> Result<PolicyResponse, String> {
        let encoded = serde_json::to_string(request)
            .map_err(|_| "Could not encode a policy request.".to_string())?;
        writeln!(self.stdin, "{encoded}")
            .and_then(|_| self.stdin.flush())
            .map_err(|_| "Policy process is not accepting commands.".to_string())?;
        let mut line = String::new();
        let read = self
            .stdout
            .read_line(&mut line)
            .map_err(|err| format!("Policy process stopped: {err}"))?;
        if read == 0 {
            return Err("Policy process closed the response pipe.".into());
        }
        serde_json::from_str(line.trim())
            .map_err(|_| "Policy process returned a response NisDive could not read.".into())
    }
}

impl Drop for PolicyClient {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::spoken_summary;

    #[test]
    fn speech_is_the_reply_not_the_audit_trail() {
        let run = "Observed and redacted the screen (3840x1080, redacted regions: 0).\nPlanned 1 action(s).\nNisDive: Scrolling down.\nAllowed (Standard). The policy process performed the action.\nverified: the redacted screen changed\naudit: the policy process appended the decision to this lane's log.";
        assert_eq!(spoken_summary(run, Some("Scrolling down.".into())), "Scrolling down.");
        assert_eq!(spoken_summary(run, None), "Done.");
        let chat = "Observed and redacted the screen (1x1, redacted regions: 0).\nNisDive: Not much! What can I do for you?\nNo desktop action was needed.";
        assert_eq!(
            spoken_summary(chat, Some("Not much! What can I do for you?".into())),
            "Not much! What can I do for you?"
        );
        let denied = "Planned 1 action(s).\nThe window changed before the action, so NisDive did not send it.";
        assert_eq!(
            spoken_summary(denied, Some("Opening Notepad.".into())),
            "The window changed before the action, so NisDive did not send it."
        );
        assert_eq!(spoken_summary("Listening. Release Ctrl+Shift+Space, tap Talk again, or press Esc.", None), "");
        let status = "NisDive\nphase: 7\nlane: personal\nkill switch: armed";
        assert_eq!(spoken_summary(status, None), "NisDive is ready.");
    }
}
