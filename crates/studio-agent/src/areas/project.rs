//! The project as a whole.

use crate::commands::Spec;
use crate::tool::{Annotations, Area};

/// The commands in this area that are tools.
pub(crate) const SPECS: &[Spec] = &[Spec {
    variant: "RenameProject",
    name: "project.rename",
    area: Area::Project,
    title: "Rename the project",
    annotations: Annotations::SETS,
    default: false,
    names: &[],
}];
