use std::{fs, io};

use crate::*;

pub(crate) fn generated(width: u32, height: u32, seed: u8) -> Image {
    let mut rgba = Vec::new();
    for y in 0..height {
        for x in 0..width {
            rgba.extend([(x * 5) as u8, (y * 7) as u8, seed, 255]);
        }
    }
    Image::from_rgba(width, height, rgba).unwrap()
}

fn no_text(_: &mut Image, _: Point, _: &str) -> io::Result<()> {
    Ok(())
}

#[test]
fn crop_roundtrip_and_annotations_keep_source_pixels_and_dimensions() {
    let original = generated(180, 130, 90);
    let image = original
        .crop(Region::between(
            Point { x: 65, y: 55 },
            Point { x: 15, y: 25 },
        ))
        .unwrap();
    assert_eq!(image.dimensions(), (50, 30));
    assert_eq!(&image.rgba()[..4], &[75, 175, 90, 255]);
    assert!(
        original
            .crop(Region::between(Point { x: 3, y: 8 }, Point { x: 3, y: 17 }))
            .is_err()
    );
    let mut editor = Editor::new(image.clone());
    editor.add(Annotation::Mosaic(Region {
        left: 2,
        top: 2,
        right: 22,
        bottom: 24,
    }));
    let mosaic = editor.render(no_text).unwrap();
    assert_ne!(mosaic, image);
    editor.add(Annotation::Arrow(
        Point { x: 1, y: 1 },
        Point { x: 34, y: 20 },
    ));
    editor.add(Annotation::Rectangle(Region {
        left: 10,
        top: 4,
        right: 32,
        bottom: 24,
    }));
    let finished = editor.render(no_text).unwrap();
    assert_ne!(finished, mosaic);
    assert_eq!(finished.dimensions(), image.dimensions());
    editor.undo();
    editor.undo();
    assert_eq!(editor.render(no_text).unwrap(), mosaic);
    editor.redo();
    editor.redo();
    assert_eq!(editor.render(no_text).unwrap(), finished);
    editor.undo();
    editor.add(Annotation::Mosaic(Region {
        left: 22,
        top: 6,
        right: 44,
        bottom: 18,
    }));
    let edited = editor.render(no_text).unwrap();
    editor.redo();
    assert_eq!(editor.render(no_text).unwrap(), edited);

    let directory = tempfile::tempdir().unwrap();
    let png = directory.path().join("weave-test.png");
    finished.write_png(fs::File::create(&png).unwrap()).unwrap();
    assert_eq!(Image::open_png(&png).unwrap(), finished);
    assert_eq!(original, generated(180, 130, 90));
}

#[test]
fn duplicate_sources_restart_and_take_down_preserve_the_same_png() {
    let directory = tempfile::tempdir().unwrap();
    let external = directory.path().join("incoming.png");
    let original = generated(58, 42, 111);
    original
        .write_png(fs::File::create(&external).unwrap())
        .unwrap();
    let selected_root = directory.path().join("shelf");
    let mut shelf = Shelf::open(&selected_root).unwrap();
    let index = shelf.save(&Image::open_png(&external).unwrap()).unwrap();
    assert_eq!(shelf.save(&original).unwrap(), index);
    assert_eq!(shelf.cards().len(), 1);
    assert!(Shelf::open(&selected_root).is_err());
    shelf.move_to(index, 0.81).unwrap();
    let pinned = shelf.path(index).unwrap();
    drop(shelf);
    let mut shelf = Shelf::open(&selected_root).unwrap();
    assert_eq!(shelf.cards()[0].position(), 0.81);
    assert_eq!(shelf.take_down(0).unwrap(), pinned);
    assert_eq!(Image::open_png(&pinned).unwrap(), original);
    assert_eq!(Image::open_png(&external).unwrap(), original);
}

#[test]
fn overflow_clear_and_failed_recycle_preserve_files() {
    let directory = tempfile::tempdir().unwrap();
    let mut shelf = Shelf::open(directory.path()).unwrap();
    shelf.save(&generated(8, 8, 0)).unwrap();
    let oldest = shelf.path(0).unwrap();
    for seed in 1..=24 {
        shelf.save(&generated(8, 8, seed)).unwrap();
    }
    assert_eq!(shelf.cards().len(), 24);
    assert!(oldest.exists());
    assert!(
        shelf
            .cards()
            .iter()
            .all(|c| c.file() != oldest.file_name().unwrap())
    );
    let remaining = shelf.path(0).unwrap();
    let returned = shelf
        .discard(0, |_| Err(io::Error::other("fixture recycle denied")))
        .unwrap();
    assert!(matches!(returned, Discarded::Preserved {path,..} if path == remaining));
    assert_eq!(shelf.cards().len(), 23);
    assert!(remaining.exists());
    let missing = shelf.path(0).unwrap();
    fs::remove_file(missing).unwrap();
    assert!(matches!(
        shelf
            .discard(0, |_| panic!("missing files do not reach the recycle API"))
            .unwrap(),
        Discarded::AlreadyMissing
    ));
    shelf.clear().unwrap();
    assert!(shelf.cards().is_empty());
    assert_eq!(
        fs::read_dir(directory.path().join("images"))
            .unwrap()
            .count(),
        24
    );
}

#[test]
fn rope_load_sway_and_capture_threshold_terminate() {
    let light = [(0.4, 2000.0)];
    let heavy = [(0.4, 16000.0)];
    assert_eq!(rope_height(0.0, heavy.into_iter()), 0.0);
    assert_eq!(rope_height(1.0, heavy.into_iter()), 0.0);
    assert!(rope_height(0.4, heavy.into_iter()) > rope_height(0.4, light.into_iter()));
    assert!(rope_height(0.5, std::iter::repeat_n((0.5, 16000.0), 24)) <= 76.0);
    assert_eq!(swing_offset(18.0, 0.0), 0.0);
    assert!(swing_offset(18.0, 0.13).abs() > 2.0);
    assert!(swing_offset(18.0, 1.0).abs() < 0.1);
}
