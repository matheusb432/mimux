//! Kitty graphics images in render frames, over invented images.
#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, reason = "test fixtures and assertions")]

use std::{
    num::{NonZeroU16, NonZeroU32},
    sync::Arc,
    time::Instant,
};

use mimux_terminal_engine::{
    CellPixelSize, CursorShape, EngineOptions, FrameDamage, GridSize, ImageLayer, ImagePlacement,
    Padding, RenderFrame, Rgb, SurfaceLayout, TerminalDefaults, TerminalEngine,
};

const CELL_WIDTH_PX: u32 = 10;
const CELL_HEIGHT_PX: u32 = 20;
const STORAGE_BYTES_MAX: u32 = 1_000_000;

/// Two pixels, red then blue, as kitty's 24-bit RGB format.
const RED_BLUE_RGB: &str = "/wAAAAD/";
const RED_RGB: &str = "/wAA";
const BLUE_RGB: &str = "AAD/";
const GREEN_RGB: &str = "AP8A";
/// One half-transparent green pixel as a PNG.
const GREEN_PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGNg+M/QAAADggGA8sg/+gAAAABJRU5ErkJggg==";

fn engine(storage_bytes_max: u32) -> TerminalEngine {
    let mut engine = TerminalEngine::new(EngineOptions {
        layout: SurfaceLayout {
            grid: GridSize::new(NonZeroU16::new(8).unwrap(), NonZeroU16::new(4).unwrap()),
            cell: CellPixelSize::new(
                NonZeroU32::new(CELL_WIDTH_PX).unwrap(),
                NonZeroU32::new(CELL_HEIGHT_PX).unwrap(),
            ),
            padding: Padding::default(),
        },
        scrollback_bytes_max: 1_000_000,
    })
    .unwrap();
    engine
        .set_defaults(&TerminalDefaults {
            foreground: Rgb::default(),
            background: Rgb::default(),
            cursor_color: None,
            palette: Box::new([None; 256]),
            cursor_shape: CursorShape::Block,
            cursor_blinking: false,
            image_storage_bytes_max: storage_bytes_max,
            clipboard_write_bytes_max: usize::MAX,
        })
        .unwrap();
    engine
}

fn kitty(control: &str, payload: &str) -> Vec<u8> {
    format!("\x1b_G{control};{payload}\x1b\\").into_bytes()
}

fn rendered(engine: &mut TerminalEngine) -> RenderFrame {
    let mut frame = RenderFrame::default();
    engine.update_frame(&mut frame).unwrap();
    frame
}

#[test]
fn a_placed_image_shows_at_the_cursor_with_its_pixels_as_rgba() {
    let mut engine = engine(STORAGE_BYTES_MAX);
    let mut frame = rendered(&mut engine);
    engine.feed(b"\r\n  ");
    engine.feed(&kitty("a=T,i=4,f=24,s=2,v=1,c=3,r=1,q=2", RED_BLUE_RGB));

    engine.update_frame(&mut frame).unwrap();
    let images = frame.images();
    assert_eq!(images.placements().len(), 1);
    let placement = &images.placements()[0];
    assert_eq!(
        *placement,
        ImagePlacement {
            image: placement.image,
            layer: ImageLayer::AboveText,
            z: 0,
            column: 2,
            row: 1,
            cell_offset: [0, 0],
            size: [3 * CELL_WIDTH_PX, CELL_HEIGHT_PX],
            source: [0, 0, 2, 1],
        }
    );
    assert_eq!(placement.image.get(), 4);
    let pixels = images.pixels(placement.image).unwrap();
    assert_eq!((pixels.width(), pixels.height()), (2, 1));
    assert_eq!(pixels.rgba()[..], [255, 0, 0, 255, 0, 0, 255, 255]);
}

#[test]
fn placing_an_image_alone_damages_the_frame_and_unchanged_pixels_are_not_copied_again() {
    let mut engine = engine(STORAGE_BYTES_MAX);
    let mut frame = rendered(&mut engine);
    engine.feed(&kitty("a=t,i=1,f=24,s=1,v=1,q=2", RED_RGB));
    engine.feed(b"\x1b7");
    engine.feed(&kitty("a=p,i=1,C=1,q=2", ""));
    assert_eq!(
        engine.update_frame(&mut frame).unwrap(),
        FrameDamage::Partial
    );
    let image = frame.images().placements()[0].image;
    let first = Arc::clone(frame.images().pixels(image).unwrap().rgba());

    engine.feed(&kitty("a=p,i=1,p=2,C=1,z=-1,q=2", ""));
    engine.update_frame(&mut frame).unwrap();
    let images = frame.images();
    assert_eq!(images.placements().len(), 2);
    assert_eq!(images.placements()[0].layer, ImageLayer::BelowText);
    assert!(Arc::ptr_eq(&first, images.pixels(image).unwrap().rgba()));

    engine.feed(&kitty("a=d,d=I,i=1,q=2", ""));
    engine.update_frame(&mut frame).unwrap();
    assert_eq!(frame.images().placements(), []);
    assert_eq!(frame.images().pixels(image), None);
}

#[test]
fn png_images_arrive_as_rgba_on_every_terminal_thread() {
    let decoded = || {
        let mut engine = engine(STORAGE_BYTES_MAX);
        engine.feed(&kitty("a=T,i=1,f=100,q=2", GREEN_PNG));
        let frame = rendered(&mut engine);
        let image = frame.images().placements()[0].image;
        frame.images().pixels(image).unwrap().rgba().to_vec()
    };
    assert_eq!(decoded(), [0, 255, 0, 128]);
    assert_eq!(
        std::thread::spawn(decoded).join().unwrap(),
        [0, 255, 0, 128]
    );
}

#[test]
fn images_from_files_and_temporary_files_are_refused() {
    // Ghostty reads a temporary file only from the temporary directory under this name.
    let path = std::env::temp_dir().join(format!(
        "tty-graphics-protocol-mimux-{}.rgb",
        std::process::id()
    ));
    let encoded_path = base64(path.to_str().unwrap().as_bytes());
    let mut engine = engine(STORAGE_BYTES_MAX);
    for medium in ["f", "t"] {
        std::fs::write(&path, [255, 0, 0]).unwrap();
        engine.feed(&kitty(
            &format!("a=T,i=1,f=24,s=1,v=1,t={medium},q=2"),
            &encoded_path,
        ));
    }
    let _ = std::fs::remove_file(&path);
    assert_eq!(rendered(&mut engine).images().placements(), []);
}

fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::new();
    for chunk in bytes.chunks(3) {
        let value = chunk
            .iter()
            .enumerate()
            .fold(0_u32, |value, (index, byte)| {
                value | u32::from(*byte) << (16 - 8 * index)
            });
        for index in 0..4 {
            text.push(if index <= chunk.len() {
                char::from(ALPHABET[(value >> (18 - 6 * index) & 0x3f) as usize])
            } else {
                '='
            });
        }
    }
    text
}

#[test]
fn a_zero_storage_limit_refuses_images_and_lowering_it_deletes_them() {
    let mut engine = engine(0);
    engine.feed(&kitty("a=T,i=1,f=24,s=1,v=1,q=2", RED_RGB));
    assert_eq!(rendered(&mut engine).images().placements(), []);

    let mut engine = self::engine(STORAGE_BYTES_MAX);
    engine.feed(&kitty("a=T,i=1,f=24,s=1,v=1,q=2", RED_RGB));
    let mut frame = rendered(&mut engine);
    assert_eq!(frame.images().placements().len(), 1);
    let mut defaults = TerminalDefaults {
        foreground: Rgb::default(),
        background: Rgb::default(),
        cursor_color: None,
        palette: Box::new([None; 256]),
        cursor_shape: CursorShape::Block,
        cursor_blinking: false,
        image_storage_bytes_max: 0,
        clipboard_write_bytes_max: usize::MAX,
    };
    engine.set_defaults(&defaults).unwrap();
    engine.update_frame(&mut frame).unwrap();
    assert_eq!(frame.images().placements(), []);

    defaults.image_storage_bytes_max = STORAGE_BYTES_MAX;
    engine.set_defaults(&defaults).unwrap();
    engine.feed(b"\x1b[?1049h");
    engine.feed(&kitty("a=T,i=2,f=24,s=1,v=1,q=2", RED_RGB));
    engine.update_frame(&mut frame).unwrap();
    assert_eq!(
        frame.images().placements().len(),
        1,
        "the alternate screen too"
    );

    // Every settings change applies the defaults again, which keeps the images.
    engine.set_defaults(&defaults).unwrap();
    engine.update_frame(&mut frame).unwrap();
    assert_eq!(frame.images().placements().len(), 1);
}

#[test]
fn a_held_frame_keeps_the_pixels_it_showed_when_the_hold_replaces_an_image() {
    let mut engine = engine(STORAGE_BYTES_MAX);
    engine.feed(&kitty("a=T,i=5,f=24,s=1,v=1,q=2", RED_RGB));
    let mut frame = rendered(&mut engine);
    let image = frame.images().placements()[0].image;
    let shown = |frame: &RenderFrame| frame.images().pixels(image).unwrap().rgba().to_vec();
    assert_eq!(shown(&frame), [255, 0, 0, 255]);

    // The capture places green over red, and the hold replaces it with blue.
    engine.feed(
        &[
            kitty("a=T,i=5,f=24,s=1,v=1,q=2", GREEN_RGB),
            b"\x1b[?2026h".to_vec(),
            kitty("a=T,i=5,f=24,s=1,v=1,q=2", BLUE_RGB),
        ]
        .concat(),
    );
    engine.update_frame(&mut frame).unwrap();
    assert_eq!(frame.images().placements().len(), 1);
    assert_eq!(shown(&frame), [255, 0, 0, 255]);

    engine.feed(b"\x1b[?2026l");
    engine.update_frame(&mut frame).unwrap();
    assert_eq!(frame.images().placements().len(), 1);
    assert_eq!(shown(&frame), [0, 0, 255, 255]);
}

#[test]
fn unicode_placeholders_show_a_virtual_placement_below_the_text() {
    let mut engine = engine(STORAGE_BYTES_MAX);
    engine.feed(&kitty("a=T,U=1,i=7,f=24,s=2,v=1,c=2,r=1,q=2", RED_BLUE_RGB));
    engine.feed(b"\r\n \x1b[38;5;7m");
    engine.feed("\u{10EEEE}\u{0305}\u{0305}\u{10EEEE}".as_bytes());
    engine.feed(b"\x1b[39m");

    let frame = rendered(&mut engine);
    assert_eq!(frame.images().placements().len(), 1);
    let placement = &frame.images().placements()[0];
    assert_eq!(placement.image.get(), 7);
    assert_eq!(placement.layer, ImageLayer::BelowText);
    assert_eq!((placement.column, placement.row), (1, 1));
    assert_eq!(placement.source, [0, 0, 2, 1]);
}

#[test]
fn a_playing_animation_asks_for_its_next_frame_and_shows_it() {
    let mut engine = engine(STORAGE_BYTES_MAX);
    engine.feed(&kitty("a=T,i=3,f=24,s=1,v=1,q=2", RED_RGB));
    engine.feed(&kitty("a=f,i=3,f=24,s=1,v=1,z=1,q=2", BLUE_RGB));
    engine.feed(&kitty("a=a,i=3,r=1,z=1,q=2", ""));
    engine.feed(&kitty("a=a,i=3,s=3,v=1,q=2", ""));
    let mut frame = rendered(&mut engine);
    let image = frame.images().placements()[0].image;
    let shown = |frame: &RenderFrame| frame.images().pixels(image).unwrap().rgba().to_vec();
    let first = shown(&frame);

    let due = engine.frame_due().unwrap();
    std::thread::sleep(due.saturating_duration_since(Instant::now()));
    engine.update_frame(&mut frame).unwrap();
    let second = shown(&frame);
    assert_ne!(first, second);
    assert!(
        engine.frame_due().is_some(),
        "a looping animation keeps playing"
    );

    engine.feed(&kitty("a=a,i=3,s=1,q=2", ""));
    engine.update_frame(&mut frame).unwrap();
    assert!(engine.frame_due().is_none());
}
