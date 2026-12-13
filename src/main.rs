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
pub mod export;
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

use std::{fs, path::Path};

use anyhow::{Context, Result, anyhow};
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

fn stage_theme(mut theme: CursorTheme, staging: &Path, args: &ParsedArgs) -> Result<()> {
    theme
        .par_cursors_mut()
        .try_for_each(|cursor| scale_cursor(cursor, args))?;

    theme.stage(staging)
}

fn stage_cursor(input: &Path, staging: &Path, args: &ParsedArgs) -> Result<()> {
    let stem = input
        .file_stem()
        .ok_or_else(|| anyhow!("no file stem for cursor_file={}", input.display()))?;
    let output = args.out.join(stem);

    let mut cursor = GenericCursor::from_path(input)
        .with_context(|| format!("while reading {} as cursor", input.display()))?;
    scale_cursor(&mut cursor, args)?;

    let file = fs::File::create_new(staging.join(stem)).with_context(|| {
        format!(
            "cannot create {} (check for duplicate output names)",
            output.display()
        )
    })?;

    cursor.write_xcursor(file)
}

fn main() -> Result<()> {
    let raw_args = Args::parse();
    let args = ParsedArgs::from_args(raw_args)?;

    // Reserve all names on the destination filesystem before publishing any output.
    let staging = tempfile::tempdir_in(&args.out)?;

    args.installer_files.par_iter().try_for_each(|d| {
        let theme = CursorTheme::from_installer_file(d)
            .with_context(|| format!("while reading dir={} as theme", d.display()))?;

        stage_theme(theme, staging.path(), &args)
    })?;

    if args.manual {
        let theme = prompt_for_theme(&args.cursor_files)?;
        stage_theme(theme, staging.path(), &args)?;
    } else {
        args.cursor_files
            .par_iter()
            .try_for_each(|input| stage_cursor(input, staging.path(), &args))?;
    }

    export::publish(staging.path(), &args.out)
}
