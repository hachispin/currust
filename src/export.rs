//! Publish complete cursor files and theme directories from the staging directory.

use std::{
    fs,
    io::{self, Read},
    path::Path,
};

use anyhow::{Context, Result, bail};

/// Check every destination before replacing any output.
///
/// ## Errors
///
/// If a destination conflicts with an input or an unrelated file, or an install fails.
pub fn publish(staging: &Path, out: &Path) -> Result<()> {
    let mut outputs = Vec::new();

    for entry in staging.read_dir()? {
        let entry = entry?;
        let dest = out.join(entry.file_name());

        let replace_dir = match dest.symlink_metadata() {
            Err(e) if e.kind() == io::ErrorKind::NotFound => false,
            Err(e) => return Err(e.into()),
            Ok(meta) if meta.is_file() && entry.file_type()?.is_file() => {
                let mut magic = [0; 4];

                if fs::File::open(&dest)?.read_exact(&mut magic).is_err() || &magic != b"Xcur" {
                    bail!(
                        "refusing to overwrite a non-Xcursor file: {}",
                        dest.display()
                    );
                }

                false
            }
            Ok(meta) if meta.is_dir() && entry.file_type()?.is_dir() => {
                let cursors = dest.join("cursors").symlink_metadata();
                let index = dest.join("index.theme").symlink_metadata();

                if !cursors.is_ok_and(|m| m.is_dir()) || !index.is_ok_and(|m| m.is_file()) {
                    bail!(
                        "refusing to overwrite a non-theme directory: {}",
                        dest.display()
                    );
                }

                check_for_sources(&dest)?;

                true
            }
            Ok(_) => bail!("refusing to overwrite {}", dest.display()),
        };

        outputs.push((entry.path(), dest, replace_dir));
    }

    for (staged, dest, replace_dir) in outputs {
        if replace_dir {
            replace_theme(&staged, &dest, out)?;
        } else {
            fs::rename(staged, &dest)
                .with_context(|| format!("cannot install {}", dest.display()))?;
        }
    }

    Ok(())
}

// The input pack can share a name with the theme being installed.
fn check_for_sources(dir: &Path) -> Result<()> {
    for entry in dir.read_dir()? {
        let entry = entry?;
        let path = entry.path();

        if entry.file_type()?.is_dir() {
            check_for_sources(&path)?;
        } else if path.extension().is_some_and(|ext| {
            ["cur", "ani", "inf", "crs"]
                .iter()
                .any(|source| ext.eq_ignore_ascii_case(source))
        }) {
            bail!("refusing to overwrite cursor source {}", path.display());
        }
    }

    Ok(())
}

fn replace_theme(staged: &Path, dest: &Path, out: &Path) -> Result<()> {
    // A rename cannot replace a populated directory. Keep the old tree on
    // the same filesystem until the new one has taken its place.
    let backup = tempfile::tempdir_in(out)?;
    let previous = backup.path().join("previous");
    fs::rename(dest, &previous)?;

    if let Err(error) = fs::rename(staged, dest) {
        if let Err(restore) = fs::rename(&previous, dest) {
            let saved = backup.keep().join("previous");
            bail!(
                "cannot install {}: {error}; restore failed: {restore}; old theme saved at {}",
                dest.display(),
                saved.display()
            );
        }

        return Err(error).with_context(|| format!("cannot install {}", dest.display()));
    }

    backup.close()?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restores_the_previous_directory_if_installation_fails() {
        let out = tempfile::tempdir().unwrap();
        let dest = out.path().join("theme");
        fs::create_dir(&dest).unwrap();
        fs::write(dest.join("index.theme"), "previous").unwrap();

        let missing = out.path().join("missing");
        let error = replace_theme(&missing, &dest, out.path()).unwrap_err();

        assert!(error.to_string().contains("cannot install"));
        assert_eq!(
            fs::read_to_string(dest.join("index.theme")).unwrap(),
            "previous"
        );
        assert_eq!(out.path().read_dir().unwrap().count(), 1);
    }
}
