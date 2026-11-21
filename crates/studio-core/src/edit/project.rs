//! The project as a whole.

use super::guards::checked_name;
use super::EditError;
use crate::model::Project;

/// Rename the project. The name is trimmed and must be 1 to 256 characters.
pub(super) fn rename(p: &mut Project, name: &str) -> Result<(), EditError> {
    p.name = checked_name(name)?;
    Ok(())
}
