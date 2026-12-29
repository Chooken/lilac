//! `lilac.toml`, the project manifest (`docs/manifest-plan.md`), read with
//! `lilac-toml`: the settings it holds ([`settings`]), and the project
//! templates `lilac init` copies ([`template`]).

#![forbid(unsafe_code)]

pub mod settings;
pub mod template;

pub use lilac_module::MANIFEST_FILE;
pub use settings::{
    bundled_dir, bundled_libraries, default_name, is_program_name, Devices, Emit, GlobalUsings,
    Import, ImportKind, InfoValue, Ios, IosManifest, Kind, Library, Manifest, Orientation,
    Overrides, Renamed, Setting, Settings, Spanned, TargetChoice, TestCode, LIB_DIR_VAR, SECTIONS,
    SETTINGS, WRITTEN_INFO,
};
pub use template::{fill, read_template, template_dir, Fill, PROJECT_TEMPLATE, TEMPLATE_DIR_VAR};

#[cfg(test)]
mod settings_tests;
