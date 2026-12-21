use nisdive_perception::{
    observe, CaptureTarget, ChangeDetector, Monitor, Observation, OcrWord, Rect, Scene, SceneWindow,
    UiNode,
};

fn scene() -> Scene {
    Scene {
        monitors: vec![
            Monitor {
                id: 1,
                bounds: Rect::new(0, 0, 40, 20),
                primary: true,
                fill: [200, 0, 0, 255],
            },
            Monitor {
                id: 2,
                bounds: Rect::new(40, 0, 30, 20),
                primary: false,
                fill: [0, 0, 200, 255],
            },
        ],
        windows: vec![
            SceneWindow {
                id: 7,
                process: "notepad.exe".into(),
                title: "Notes".into(),
                bounds: Rect::new(0, 0, 40, 20),
                fill: [240, 240, 240, 255],
                elements: vec![
                    UiNode {
                        role: "button".into(),
                        name: "Save".into(),
                        bounds: Rect::new(2, 2, 10, 6),
                        window_id: 7,
                    },
                    UiNode {
                        role: "button".into(),
                        name: "Close".into(),
                        bounds: Rect::new(14, 2, 10, 6),
                        window_id: 7,
                    },
                ],
                words: vec![
                    OcrWord {
                        text: "password".into(),
                        bounds: Rect::new(2, 2, 8, 4),
                    },
                    OcrWord {
                        text: "hunter2".into(),
                        bounds: Rect::new(12, 2, 8, 4),
                    },
                    OcrWord {
                        text: "415-555-0199".into(),
                        bounds: Rect::new(4, 12, 16, 6),
                    },
                ],
            },
            SceneWindow {
                id: 9,
                process: "chrome.exe".into(),
                title: "Chase Bank".into(),
                bounds: Rect::new(40, 0, 30, 20),
                fill: [10, 80, 20, 255],
                elements: vec![UiNode {
                    role: "button".into(),
                    name: "Transfer".into(),
                    bounds: Rect::new(44, 4, 12, 6),
                    window_id: 9,
                }],
                words: vec![OcrWord {
                    text: "balance".into(),
                    bounds: Rect::new(44, 12, 12, 4),
                }],
            },
        ],
        focused: 7,
    }
}

#[test]
fn monitors_are_selected_and_never_capture_is_redacted_before_a_view_exists() {
    let mut scene = scene();
    let monitor = observe(
        &scene,
        CaptureTarget::Monitor(1),
        &[],
        &mut ChangeDetector::new(8),
    )
    .unwrap();
    let Observation::Ready(left) = monitor else {
        panic!("monitor A should be readable");
    };
    assert_eq!(left.width, 40);
    assert!(left.pixels.chunks(4).all(|pixel| pixel != [0, 0, 200, 255]));

    let blocked = observe(&scene, CaptureTarget::Window(9), &[], &mut ChangeDetector::new(8)).unwrap();
    assert!(matches!(blocked, Observation::Blocked { .. }));
    assert!(blocked.pixels().is_none());

    let mut detector = ChangeDetector::new(8);
    let desktop = observe(&scene, CaptureTarget::Desktop, &[], &mut detector).unwrap();
    let Observation::Ready(view) = desktop else {
        panic!("desktop capture should still return a redacted view");
    };
    for y in 0..20 {
        for x in 40..70 {
            assert_eq!(view.pixel(x, y), Some([0, 0, 0, 255]), "bank pixel {x},{y}");
        }
    }
    let text = view.untrusted_text();
    assert!(!text.to_ascii_lowercase().contains("hunter2"));
    assert!(!text.to_ascii_lowercase().contains("password"));
    assert!(!text.to_ascii_lowercase().contains("chase"));
    assert!(!text.to_ascii_lowercase().contains("balance"));
    assert!(!text.to_ascii_lowercase().contains("transfer"));
    let phone = view.pixel(12, 14).unwrap();
    assert_ne!(phone, [20, 220, 20, 255]);
    assert_ne!(phone, [220, 20, 20, 255]);
    assert_ne!(phone, [0, 0, 0, 255]);
    assert_eq!(view.elements[0].overlay_id, 1);
    assert!(view.elements.iter().any(|element| element.name == "Save"));
    assert!(view.elements.iter().all(|element| element.name != "Transfer"));

    let again = observe(&scene, CaptureTarget::Desktop, &[], &mut detector).unwrap();
    let Observation::Ready(quiet) = again else {
        panic!("second desktop capture");
    };
    assert!(!quiet.change.changed);

    scene.windows[0].fill = [1, 2, 3, 255];
    let moved = observe(&scene, CaptureTarget::Desktop, &[], &mut detector).unwrap();
    let Observation::Ready(changed) = moved else {
        panic!("mutated desktop capture");
    };
    assert!(changed.change.changed);
}
