use std::path::PathBuf;

use nisdive_schema::LaneId;

pub struct Opts {
    pub home: PathBuf,
    pub lane: LaneId,
}

pub enum Args {
    Run(Opts),
    Help,
    Error(String),
}

pub fn parse_args<I>(args: I) -> Args
where
    I: IntoIterator<Item = String>,
{
    let mut home = None;
    let mut lane = None;
    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        if arg == "--listen"
            || arg.starts_with("--listen=")
            || arg == "--port"
            || arg == "--bind"
            || arg == "--update"
        {
            return Args::Error(
                "nisdive-policyd does not open network listeners or check for updates".into(),
            );
        }
        match arg.as_str() {
            "--help" | "-h" => return Args::Help,
            "--home" => match iter.next() {
                Some(value) => home = Some(PathBuf::from(value)),
                None => return Args::Error("--home needs a directory".into()),
            },
            "--lane" => match iter.next() {
                Some(value) => match LaneId::parse(&value) {
                    Some(parsed) => lane = Some(parsed),
                    None => {
                        return Args::Error(
                            "--lane must be default, work, personal, or projects".into(),
                        )
                    }
                },
                None => return Args::Error("--lane needs a lane id".into()),
            },
            other => {
                return Args::Error(format!("unknown argument '{other}'"));
            }
        }
    }
    match (home, lane) {
        (Some(home), Some(lane)) => Args::Run(Opts { home, lane }),
        _ => Args::Error("usage: nisdive-policyd --home DIR --lane LANE".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::{parse_args, Args};
    use nisdive_schema::LaneId;

    #[test]
    fn rejects_listeners_and_unknown_lanes() {
        assert!(matches!(
            parse_args(["--listen".into(), "127.0.0.1:9".into()]),
            Args::Error(_)
        ));
        assert!(matches!(
            parse_args([
                "--home".into(),
                "/tmp/nisdive".into(),
                "--lane".into(),
                "unknown".into()
            ]),
            Args::Error(_)
        ));
        match parse_args([
            "--home".into(),
            "/tmp/nisdive".into(),
            "--lane".into(),
            "work".into(),
        ]) {
            Args::Run(opts) => assert_eq!(opts.lane, LaneId::Work),
            other => panic!(
                "expected run, got help/error: {}",
                matches!(other, Args::Help)
            ),
        }
    }
}
