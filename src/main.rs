#![warn(
    clippy::pedantic,
    // nursery lints:
    clippy::use_self,
    clippy::or_fun_call,
    clippy::redundant_clone,
    clippy::equatable_if_let,
    clippy::needless_collect,
    // restriction lints:
    clippy::redundant_type_annotations,
    clippy::semicolon_inside_block,
    clippy::allow_attributes
)]
#![allow(
    clippy::enum_glob_use,
    reason = "when used, scope is restricted (e.g., inside functions)"
)]
#![allow(
    rust_analyzer::inactive_code,
    reason = "this really shouldn't be a warning tbh"
)]

pub mod cli;
pub mod cursors;
pub mod formats;
pub mod fs_utils;
pub mod themes;

/// Helper for compile-time paths for tests.
#[cfg(test)]
macro_rules! from_root {
    ($path:literal) => {
        concat!(env!("CARGO_MANIFEST_DIR"), $path)
    };
}

#[cfg(test)]
use from_root;

use crate::{
    cli::{Args, ParsedArgs, prompt_for_theme},
    cursors::generic_cursor::GenericCursor,
    themes::theme::CursorTheme,
};

use std::{
    fs::{self, File},
    path::Path,
};

use anyhow::{Context, Result, anyhow, bail};
use clap::Parser;
use rayon::iter::{IntoParallelRefIterator, ParallelIterator};

/// A warning.
#[macro_export]
macro_rules! warn {
    ($($msg:tt)*) => {
        eprintln!(
            "{} {}", ::dialoguer::console::style("[warning]").yellow(),
            ::dialoguer::console::style(format_args!($($msg)*)).yellow()
        )
    };
}

fn scale_cursor(cursor: &mut GenericCursor, args: &ParsedArgs) -> Result<()> {
    if let Some(size) = args.base_nominal_size {
        cursor.set_base_nominal_size(size)?;
    }

    for &factor in &args.scale_to {
        cursor.add_scale(factor, args.get_algorithm(factor))?;
    }

    Ok(())
}

fn save_theme(mut theme: CursorTheme, args: &ParsedArgs, staging: &Path) -> Result<()> {
    theme
        .par_cursors_mut()
        .try_for_each(|cursor| scale_cursor(cursor, args))?;

    theme.save_as_x11_theme(staging)
}

fn install(staging: &Path, out: &Path) -> Result<()> {
    for entry in staging.read_dir()? {
        let entry = entry?;
        let dest = out.join(entry.file_name());

        // Merge existing directories without following symlinks on either side.
        if entry.file_type()?.is_dir() && dest.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            install(&entry.path(), &dest)?;
        } else {
            fs::rename(entry.path(), &dest)
                .with_context(|| format!("cannot install {}", dest.display()))?;
        }
    }

    Ok(())
}

fn main() -> Result<()> {
    let raw_args = Args::parse();
    let args = ParsedArgs::from_args(raw_args)?;
    let staging = tempfile::tempdir_in(&args.out)?;

    args.installer_files.par_iter().try_for_each(|d| {
        let theme = CursorTheme::from_installer_file(d)
            .with_context(|| format!("while reading dir={} as theme", d.display()))?;

        save_theme(theme, &args, staging.path())
    })?;

    if args.manual {
        let theme = prompt_for_theme(&args.cursor_files)?;
        save_theme(theme, &args, staging.path())?;
    } else {
        args.cursor_files.par_iter().try_for_each(|f| {
            let stem = f
                .file_stem()
                .ok_or_else(|| anyhow!("no file stem for cursor_file={}", f.display()))?;
            let dest = args.out.join(stem);

            // Stripping the last extension of e.g. arrow.cur.ani can name a source.
            if dest.try_exists()?
                && dest.extension().is_some_and(|ext| {
                    ["cur", "ani", "inf", "crs"]
                        .iter()
                        .any(|e| ext.eq_ignore_ascii_case(e))
                })
            {
                bail!("refusing to overwrite cursor source {}", dest.display());
            }

            let file = File::create_new(staging.path().join(stem)).with_context(|| {
                format!("cannot create {} (duplicate output name?)", dest.display())
            })?;
            let mut cursor = GenericCursor::from_path(f)
                .with_context(|| format!("while reading f={} as cursor", f.display()))?;
            scale_cursor(&mut cursor, &args)?;

            cursor.write_xcursor(file)
        })?;
    }

    install(staging.path(), &args.out)
}
