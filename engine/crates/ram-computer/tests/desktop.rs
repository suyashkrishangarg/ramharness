//! The real desktop. Ignored by default: run them on a machine with a
//! signed-in screen (`cargo test -p ram-computer -- --ignored`). They read
//! the screen and move the mouse, then put it back; they never click or
//! type.

#[test]
#[ignore = "needs a signed-in desktop"]
fn the_screen_is_captured() {
    let desktop = ram_computer::desktop().unwrap_or_else(|err| panic!("desktop: {err}"));
    let frame = desktop
        .capture()
        .unwrap_or_else(|err| panic!("capture: {err}"));
    assert!(
        frame.width >= 640 && frame.height >= 400,
        "{}x{}",
        frame.width,
        frame.height
    );
    assert_eq!(frame.rgba.len(), (frame.width * frame.height * 4) as usize);
    let first = &frame.rgba[..4];
    assert!(
        frame
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .any(|pixel| pixel[..] != *first),
        "the capture is one flat colour: the screen was not read"
    );
    assert!(
        frame
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .all(|pixel| pixel[3] == 255)
    );
}

#[test]
#[ignore = "needs a signed-in desktop"]
fn the_mouse_moves_and_is_put_back() {
    let desktop = ram_computer::desktop().unwrap_or_else(|err| panic!("desktop: {err}"));
    let before = desktop
        .cursor()
        .unwrap_or_else(|err| panic!("cursor: {err}"));
    desktop
        .move_to(5, 7)
        .unwrap_or_else(|err| panic!("move: {err}"));
    let moved = desktop
        .cursor()
        .unwrap_or_else(|err| panic!("cursor: {err}"));
    desktop
        .move_to(before.0, before.1)
        .unwrap_or_else(|err| panic!("move back: {err}"));
    assert_eq!(moved, (5, 7));
}
