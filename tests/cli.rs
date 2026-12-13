#![cfg(target_os = "linux")]

use std::{
    ffi::CString,
    fs::{self, File},
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    process::{Command, Output},
    ptr::NonNull,
    slice,
};

use ico::{IconDir, IconDirEntry, IconImage, ResourceType};
use tempfile::tempdir;
use x11::xcursor::{XcursorFilenameLoadAllImages, XcursorImages, XcursorImagesDestroy};

fn fixture(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("testing/fixtures")
        .join(path)
}

fn currust(input: &Path, out: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_currust"));
    command.arg(input).arg("--out").arg(out);
    command
}

fn run_success(command: &mut Command) -> Output {
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "{command:?} failed with {}\n{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );

    output
}

fn run_failure(command: &mut Command, expected_error: &str) {
    let output = command.output().unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(
        !output.status.success(),
        "{command:?} unexpectedly succeeded"
    );
    assert!(stderr.contains(expected_error), "{command:?}: {stderr}");
    assert!(!stderr.contains("panicked"), "{command:?}: {stderr}");
}

fn assert_alias(cursors: &Path, alias: &str, target: &str) {
    let path = cursors.join(alias);
    let link = fs::read_link(&path)
        .unwrap_or_else(|err| panic!("could not read alias {}: {err}", path.display()));
    assert_eq!(link, Path::new(target), "alias {alias}");
    assert!(
        path.is_file(),
        "{} does not resolve to a file",
        path.display()
    );
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Frame {
    size: u32,
    dimensions: (u32, u32),
    hotspot: (u32, u32),
    delay: u32,
}

fn read_frames(path: &Path) -> Vec<Frame> {
    struct LoadedImages(NonNull<XcursorImages>);

    impl Drop for LoadedImages {
        fn drop(&mut self) {
            // SAFETY: This is the handle returned by libXcursor, owned by this guard.
            unsafe { XcursorImagesDestroy(self.0.as_ptr()) };
        }
    }

    let filename = CString::new(path.as_os_str().as_bytes()).unwrap();
    // SAFETY: The C string stays live and null-terminated throughout the call.
    let images = unsafe { XcursorFilenameLoadAllImages(filename.as_ptr()) };
    let images = LoadedImages(
        NonNull::new(images)
            .unwrap_or_else(|| panic!("libXcursor could not load {}", path.display())),
    );

    // SAFETY: The guard keeps the returned list and all its images alive while we copy metadata.
    unsafe {
        let images = images.0.as_ref();
        assert!(images.nimage > 0, "no images in {}", path.display());
        let entries = slice::from_raw_parts(images.images, usize::try_from(images.nimage).unwrap());

        entries
            .iter()
            .map(|&entry| {
                let image = &*entry;
                Frame {
                    size: image.size,
                    dimensions: (image.width, image.height),
                    hotspot: (image.xhot, image.yhot),
                    delay: image.delay,
                }
            })
            .collect()
    }
}

#[test]
fn converts_inf_theme() {
    let out = tempdir().unwrap();
    run_success(&mut currust(&fixture("neuro/Install.inf"), out.path()));

    let theme = out.path().join("Neuro-sama Cursor");
    let index = fs::read_to_string(theme.join("index.theme")).unwrap();
    assert!(index.lines().any(|line| line == "[Icon Theme]"));
    assert!(index.lines().any(|line| line == "Name=Neuro-sama Cursor"));

    let cursors = theme.join("cursors");
    assert_alias(&cursors, "default", "arrow");
    assert_alias(&cursors, "left_ptr_help", "help");
    assert_alias(&cursors, "ns-resize", "top_side");

    assert_eq!(
        read_frames(&cursors.join("left_ptr_help")),
        [Frame {
            size: 32,
            dimensions: (32, 32),
            hotspot: (0, 0),
            delay: 100,
        }; 21]
    );
}

fn assert_unnamed_theme(theme: &Path, stderr: &[u8]) {
    let name = theme.file_name().unwrap().to_str().unwrap();
    let hash = name.strip_prefix("unnamed-theme-").unwrap();
    assert_eq!(hash.len(), 16);
    assert!(hash.bytes().all(|byte| byte.is_ascii_hexdigit()));

    let stderr = String::from_utf8_lossy(stderr);
    assert!(
        stderr.contains(&format!("blank theme name, using '{name}'")),
        "{stderr}"
    );

    let index = fs::read_to_string(theme.join("index.theme")).unwrap();
    assert!(
        index
            .lines()
            .any(|line| line.strip_prefix("Name=") == Some(name))
    );
}

#[test]
fn converts_crs_theme() {
    let out = tempdir().unwrap();
    let output = run_success(&mut currust(
        &fixture("kasane-teto/kasane-teto.crs"),
        out.path(),
    ));

    let mut themes = fs::read_dir(out.path()).unwrap();
    let theme = themes.next().unwrap().unwrap().path();
    assert!(themes.next().is_none());
    assert_unnamed_theme(&theme, &output.stderr);

    let cursors = theme.join("cursors");
    assert_alias(&cursors, "default", "arrow");
    assert_alias(&cursors, "not-allowed", "circle");
    assert_alias(&cursors, "pointer", "hand");

    assert_eq!(
        read_frames(&cursors.join("default")),
        [Frame {
            size: 32,
            dimensions: (32, 32),
            hotspot: (0, 0),
            delay: 400,
        }; 2]
    );
    assert_eq!(
        read_frames(&cursors.join("not-allowed")),
        [Frame {
            size: 32,
            dimensions: (32, 32),
            hotspot: (6, 21),
            delay: 0,
        }]
    );
}

#[test]
fn resolves_windows_subdirectories_in_crs() {
    let directory = tempdir().unwrap();
    let installer = directory.path().join("install.crs");
    let nested = directory.path().join("Cursors");
    let out = directory.path().join("out");
    fs::create_dir(&nested).unwrap();
    fs::copy(fixture("neuro/Neuro help.ani"), nested.join("help.ani")).unwrap();
    fs::write(&installer, "[Help]\nPath=cursors\\help.ani\n").unwrap();

    run_success(&mut currust(&installer, &out));

    let theme = fs::read_dir(out).unwrap().next().unwrap().unwrap().path();
    assert_eq!(read_frames(&theme.join("cursors/help")).len(), 21);
}

#[test]
fn replaces_the_whole_theme_with_a_fresh_export() {
    let directory = tempdir().unwrap();
    let dir = directory.path();
    let out = dir.join("out");
    let installer = dir.join("theme.crs");
    fs::copy(fixture("neuro/Neuro help.ani"), dir.join("help.ani")).unwrap();
    fs::copy(fixture("neuro/Neuro normal.ani"), dir.join("normal.ani")).unwrap();
    fs::write(
        &installer,
        "[Arrow]\nPath=normal.ani\n[Help]\nPath=help.ani\n",
    )
    .unwrap();
    run_success(&mut currust(&installer, &out));

    let theme = fs::read_dir(&out).unwrap().next().unwrap().unwrap().path();
    let index = theme.join("index.theme");
    let cursors = theme.join("cursors");
    assert_alias(&cursors, "left_ptr_help", "help");
    let help = fs::read(cursors.join("help")).unwrap();
    assert_ne!(fs::read(cursors.join("arrow")).unwrap(), help);
    fs::write(cursors.join("hand"), &help).unwrap();
    let original = fs::read_to_string(&index).unwrap();
    assert!(!original.contains("# currust cursors:"));
    fs::write(&index, "[Icon Theme]\nComment=custom\nInherits=Breeze\n").unwrap();
    fs::write(theme.join("extra"), "old").unwrap();

    fs::write(&installer, "[Arrow]\nPath=help.ani\n").unwrap();
    run_success(&mut currust(&installer, &out));

    assert_eq!(fs::read(cursors.join("default")).unwrap(), help);
    assert_eq!(fs::read_to_string(&index).unwrap(), original);
    assert!(!theme.join("extra").exists());
    assert!(!cursors.join("hand").exists());
    assert!(!cursors.join("help").exists());
    assert!(!cursors.join("left_ptr_help").is_symlink());
}

#[test]
fn protects_source_directories_and_symlinks_during_replacement() {
    let directory = tempdir().unwrap();
    let out = directory.path();
    let installer = fixture("neuro/Install.inf");
    let theme = out.join("Neuro-sama Cursor");
    let nested = theme.join("cursors");
    fs::create_dir_all(&nested).unwrap();
    fs::write(theme.join("index.theme"), "[Icon Theme]").unwrap();
    let source = nested.join("input.ANI");
    let bytes = fs::read(fixture("neuro/Neuro help.ani")).unwrap();
    fs::write(&source, &bytes).unwrap();

    run_failure(
        &mut currust(&installer, out),
        "refusing to overwrite cursor source",
    );
    assert_eq!(fs::read(&source).unwrap(), bytes);

    let moved = out.join("elsewhere");
    fs::rename(&theme, &moved).unwrap();
    std::os::unix::fs::symlink(&moved, &theme).unwrap();
    run_failure(&mut currust(&installer, out), "refusing to overwrite");
    assert!(theme.is_symlink());
    assert_eq!(fs::read(source).unwrap(), bytes);
}

#[test]
fn rejects_colliding_themes_and_standalone_files_before_publication() {
    let directory = tempdir().unwrap();
    let out = directory.path().join("out");
    let installer = fixture("neuro/Install.inf");
    let cursor = directory.path().join("Neuro-sama Cursor.ani");
    fs::copy(fixture("neuro/Neuro normal.ani"), &cursor).unwrap();

    for other in [&installer, &cursor] {
        run_failure(
            currust(&installer, &out).arg(other),
            "duplicate output names",
        );
        assert_eq!(fs::read_dir(&out).unwrap().count(), 0);
    }
}

#[test]
fn keeps_unnamed_installer_themes_separate() {
    let directory = tempdir().unwrap();
    let first = Path::new("first/install.crs");
    let second = Path::new("second/install.crs");
    let out = directory.path().join("out");

    for (relative_path, role) in [(first, "Arrow"), (second, "Help")] {
        let installer = directory.path().join(relative_path);
        let parent = installer.parent().unwrap();
        fs::create_dir(parent).unwrap();
        fs::copy(fixture("neuro/Neuro help.ani"), parent.join("cursor.ani")).unwrap();
        fs::write(installer, format!("[{role}]\nPath=cursor.ani\n")).unwrap();
    }

    let output = run_success(
        currust(&directory.path().join(first), &out).arg(directory.path().join(second)),
    );
    let themes: Vec<_> = fs::read_dir(&out)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert_eq!(themes.len(), 2);
    let theme_for = |cursor| {
        themes
            .iter()
            .find(|theme| theme.join("cursors").join(cursor).is_file())
            .unwrap()
    };
    assert_ne!(theme_for("arrow"), theme_for("help"));

    let repeated = run_success(
        currust(second, &out)
            .arg(first)
            .current_dir(directory.path()),
    );
    assert_eq!(fs::read_dir(&out).unwrap().count(), 2);

    for theme in themes {
        assert_unnamed_theme(&theme, &output.stderr);
        assert_unnamed_theme(&theme, &repeated.stderr);
    }
}

fn cursor_entry(size: u32, hotspot: (u16, u16)) -> IconDirEntry {
    let mut image = IconImage::new(size, size);
    image.set_cursor_hotspot(Some(hotspot));
    IconDirEntry::encode(&image).unwrap()
}

#[test]
fn replaces_a_standalone_cursor_only_after_successful_conversion() {
    let directory = tempdir().unwrap();
    let dir = directory.path();
    let input = dir.join("pointer.cur");
    let output = dir.join("pointer");
    let mut cursor = IconDir::new(ResourceType::Cursor);
    cursor.add_entry(cursor_entry(32, (3, 4)));
    cursor.write(File::create(&input).unwrap()).unwrap();
    run_success(currust(&input, dir).args(["--scale-to", "2"]));
    let before = fs::read(&output).unwrap();
    assert_eq!(read_frames(&output).len(), 2);

    run_failure(currust(&input, dir).args(["--scale-to", "65"]), "2080x2080");
    assert_eq!(fs::read(&output).unwrap(), before);

    run_success(&mut currust(&input, dir));
    assert_eq!(
        read_frames(&output),
        [Frame {
            size: 32,
            dimensions: (32, 32),
            hotspot: (3, 4),
            delay: 0,
        }]
    );
}

#[test]
fn refuses_to_replace_an_existing_source_or_follow_an_output_link() {
    let directory = tempdir().unwrap();
    let dir = directory.path();
    let source = dir.join("pointer.cur");
    let input = dir.join("pointer.cur.ani");
    let cursor = animated_cursor([0, 1, 0], ANI_FRAME_HOTSPOTS);
    fs::write(&input, &cursor).unwrap();
    let mut original = IconDir::new(ResourceType::Cursor);
    original.add_entry(cursor_entry(16, (2, 3)));
    original.write(File::create(&source).unwrap()).unwrap();
    let before = fs::read(&source).unwrap();

    run_failure(&mut currust(&input, dir), "refusing to overwrite");
    assert_eq!(fs::read(&source).unwrap(), before);

    let link = dir.join("pointer");
    std::os::unix::fs::symlink(&input, &link).unwrap();
    run_failure(&mut currust(&source, dir), "refusing to overwrite");
    assert!(link.is_symlink());
    assert_eq!(fs::read(&input).unwrap(), cursor);
}

#[test]
fn duplicate_cursor_destinations_leave_no_partial_batch() {
    let directory = tempdir().unwrap();
    let dir = directory.path();
    let out = dir.join("out");
    let first = dir.join("first.ani");
    let second = dir.join("second.ani");
    let duplicate = dir.join("second.cur");
    fs::copy(fixture("neuro/Neuro help.ani"), &first).unwrap();
    fs::copy(fixture("neuro/Neuro normal.ani"), &second).unwrap();
    let mut cursor = IconDir::new(ResourceType::Cursor);
    cursor.add_entry(cursor_entry(16, (2, 3)));
    cursor.write(File::create(&duplicate).unwrap()).unwrap();

    run_failure(
        currust(&first, &out).arg(&second).arg(&duplicate),
        "duplicate output names",
    );
    assert_eq!(fs::read_dir(out).unwrap().count(), 0);
}

#[test]
fn adds_cur_sizes_and_preserves_native_images() {
    let directory = tempdir().unwrap();
    let input = directory.path().join("multi-size.cur");
    let out = directory.path().join("out");
    let mut cursor = IconDir::new(ResourceType::Cursor);
    cursor.add_entry(cursor_entry(64, (7, 11)));
    cursor.add_entry(cursor_entry(32, (3, 5)));
    cursor.write(File::create(&input).unwrap()).unwrap();

    run_success(currust(&input, &out).args([
        "--base-nominal-size",
        "24",
        "--scale-with",
        "nearest",
        "--scale-to",
        "0.5",
        "1.5",
    ]));

    let mut frames = read_frames(&out.join("multi-size"));
    frames.sort_unstable_by_key(|frame| frame.size);
    assert_eq!(
        frames,
        [
            Frame {
                size: 12,
                dimensions: (16, 16),
                hotspot: (1, 2),
                delay: 0,
            },
            Frame {
                size: 24,
                dimensions: (32, 32),
                hotspot: (3, 5),
                delay: 0,
            },
            Frame {
                size: 36,
                dimensions: (48, 48),
                hotspot: (4, 7),
                delay: 0,
            },
            Frame {
                size: 48,
                dimensions: (64, 64),
                hotspot: (7, 11),
                delay: 0,
            },
        ]
    );
}

#[test]
fn rejects_duplicate_nominal_sizes_when_scaling() {
    let directory = tempdir().unwrap();
    let input = directory.path().join("multi-size.cur");
    let out = directory.path().join("out");
    let mut cursor = IconDir::new(ResourceType::Cursor);

    for size in [16, 32, 64] {
        cursor.add_entry(cursor_entry(size, (0, 0)));
    }

    cursor.write(File::create(&input).unwrap()).unwrap();

    let cases: &[(&[&str], u32)] = &[
        (&["--scale-to", "1.5", "1.51"], 48),
        (&["--scale-to", "1.5", "1.5"], 48),
        (&["--scale-to", "2"], 64),
        (&["--base-nominal-size", "1"], 1),
    ];

    for &(args, size) in cases {
        run_failure(
            currust(&input, &out).args(args),
            &format!("duplicate nominal size {size}"),
        );
        assert!(!out.join("multi-size").exists());
    }
}

#[test]
fn rejects_invalid_scaled_dimensions_before_writing() {
    let directory = tempdir().unwrap();
    let input = directory.path().join("thin.cur");
    let out = directory.path().join("out");
    let mut image = IconImage::new(1, 32);
    image.set_cursor_hotspot(Some((0, 0)));
    let mut cursor = IconDir::new(ResourceType::Cursor);
    cursor.add_entry(IconDirEntry::encode(&image).unwrap());
    cursor.write(File::create(&input).unwrap()).unwrap();

    for (scale, dimensions) in [("65", "65x2080"), ("0.5", "0x16")] {
        run_failure(
            currust(&input, &out).args(["--scale-to", scale]),
            dimensions,
        );
        assert!(!out.join("thin").exists());
    }

    run_success(currust(&input, &out).args(["--scale-to", "64"]));
    assert_eq!(read_frames(&out.join("thin"))[1].dimensions, (64, 2048));
}

#[test]
fn rejects_duplicate_sizes_in_cur() {
    let directory = tempdir().unwrap();
    let input = directory.path().join("duplicate.cur");
    let out = directory.path().join("out");
    let mut cursor = IconDir::new(ResourceType::Cursor);
    cursor.add_entry(cursor_entry(32, (0, 0)));
    cursor.add_entry(cursor_entry(32, (1, 1)));
    cursor.write(File::create(&input).unwrap()).unwrap();

    run_failure(&mut currust(&input, &out), "duplicate nominal size 32");
    assert!(!out.join("duplicate").exists());
}

fn riff_chunk(id: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut chunk = id.to_vec();
    chunk.extend(u32::try_from(data.len()).unwrap().to_le_bytes());
    chunk.extend_from_slice(data);

    if !data.len().is_multiple_of(2) {
        chunk.push(0);
    }

    chunk
}

fn riff_numbers(id: &[u8; 4], values: &[u32]) -> Vec<u8> {
    let data: Vec<_> = values
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect();
    riff_chunk(id, &data)
}

const ANI_FRAME_HOTSPOTS: [&[(u16, u16)]; 2] = [&[(1, 2)], &[(3, 4)]];

fn animated_cursor(sequence: [u32; 3], frame_hotspots: [&[(u16, u16)]; 2]) -> Vec<u8> {
    let entries =
        frame_hotspots.map(|hotspots| hotspots.iter().map(|&spot| cursor_entry(8, spot)).collect());

    ani_with_timings(&sequence, entries, 6, Some(&[1, 6, 12]))
}

fn ani_with_timings(
    sequence: &[u32],
    entries: [Vec<IconDirEntry>; 2],
    default_delay: u32,
    rates: Option<&[u32]>,
) -> Vec<u8> {
    let mut frames = b"fram".to_vec();

    for frame in entries {
        let mut cursor = IconDir::new(ResourceType::Cursor);

        for entry in frame {
            cursor.add_entry(entry);
        }

        let mut icon = Vec::new();
        cursor.write(&mut icon).unwrap();
        frames.extend(riff_chunk(b"icon", &icon));
    }

    let mut animation = b"ACON".to_vec();
    let steps = u32::try_from(sequence.len()).unwrap();
    animation.extend(riff_numbers(
        b"anih",
        &[36, 2, steps, 0, 0, 0, 0, default_delay, 3],
    ));

    if let Some(rates) = rates {
        animation.extend(riff_numbers(b"rate", rates));
    }

    animation.extend(riff_numbers(b"seq ", sequence));
    animation.extend(riff_chunk(b"LIST", &frames));

    riff_chunk(b"RIFF", &animation)
}

#[test]
fn checks_ani_delay_limit_before_converting_to_milliseconds() {
    let directory = tempdir().unwrap();
    let input = directory.path().join("delay.ani");
    let out = directory.path().join("out");
    let frames = || [vec![cursor_entry(8, (0, 0))], vec![cursor_entry(8, (1, 1))]];

    for delay in [4_295_000, 3601, u32::MAX] {
        for bytes in [
            ani_with_timings(&[0, 1], frames(), delay, None),
            ani_with_timings(&[0, 1], frames(), 6, Some(&[6, delay])),
        ] {
            fs::write(&input, bytes).unwrap();
            run_failure(&mut currust(&input, &out), "exceeds 60 seconds");
            assert!(!out.join("delay").exists());
        }
    }

    let bytes = ani_with_timings(&[0, 1], frames(), u32::MAX, Some(&[3600, 6]));
    fs::write(&input, bytes).unwrap();
    run_success(&mut currust(&input, &out));
    let delays: Vec<_> = read_frames(&out.join("delay"))
        .iter()
        .map(|f| f.delay)
        .collect();
    assert_eq!(delays, [60_000, 100]);
}

#[test]
fn requires_each_ani_size_at_every_step_regardless_of_entry_order() {
    let directory = tempdir().unwrap();
    let input = directory.path().join("sizes.ani");
    let out = directory.path().join("out");
    let small = || cursor_entry(16, (1, 2));
    let large = || cursor_entry(32, (3, 4));

    for frames in [
        [vec![small()], vec![large()]],
        [vec![small(), large()], vec![large()]],
    ] {
        fs::write(&input, ani_with_timings(&[0, 1], frames, 6, None)).unwrap();
        run_failure(&mut currust(&input, &out), "expected 2 frames per size");
        assert!(!out.join("sizes").exists());
    }

    let frames = [
        vec![small(), large()],
        vec![cursor_entry(32, (5, 6)), cursor_entry(16, (7, 8))],
    ];
    let bytes = ani_with_timings(&[0, 1], frames, 6, Some(&[3, 6]));
    fs::write(&input, bytes).unwrap();
    run_success(&mut currust(&input, &out));

    let mut decoded = read_frames(&out.join("sizes"));
    decoded.sort_by_key(|f| f.size);
    let playback: Vec<_> = decoded
        .iter()
        .map(|f| (f.size, f.hotspot, f.delay))
        .collect();
    assert_eq!(
        playback,
        [
            (16, (1, 2), 50),
            (16, (7, 8), 100),
            (32, (3, 4), 50),
            (32, (5, 6), 100),
        ]
    );
}

#[test]
fn preserves_ani_playback_order_and_step_delays() {
    let directory = tempdir().unwrap();
    let input = directory.path().join("sequenced.ani");
    let out = directory.path().join("out");
    fs::write(&input, animated_cursor([1, 0, 1], ANI_FRAME_HOTSPOTS)).unwrap();

    run_success(&mut currust(&input, &out));

    let frames = read_frames(&out.join("sequenced"));
    let playback: Vec<_> = frames
        .iter()
        .map(|frame| (frame.hotspot, frame.delay))
        .collect();
    assert_eq!(playback, [((3, 4), 17), ((1, 2), 100), ((3, 4), 200)]);
}

#[test]
fn rejects_malformed_ani() {
    let directory = tempdir().unwrap();
    let out = directory.path().join("out");
    let mut truncated = animated_cursor([1, 0, 1], ANI_FRAME_HOTSPOTS);
    truncated.truncate(truncated.len() - 4);

    for (name, bytes, expected_error) in [
        (
            "bad-sequence",
            animated_cursor([1, 2, 1], ANI_FRAME_HOTSPOTS),
            "go out of bounds",
        ),
        ("truncated", truncated, "outside of blob"),
        (
            "duplicate-size",
            animated_cursor([1, 0, 1], [&[(1, 2), (2, 3)], &[(3, 4), (4, 5)]]),
            "duplicate nominal size 8",
        ),
    ] {
        let input = directory.path().join(format!("{name}.ani"));
        fs::write(&input, bytes).unwrap();

        run_failure(&mut currust(&input, &out), expected_error);
        assert!(!out.join(name).exists());
    }
}
