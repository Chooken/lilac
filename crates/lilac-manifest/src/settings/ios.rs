//! `[ios]`: what an iOS app's bundle, signing and install need
//! (`docs/ios-plan.md`). Read on every target, used only when the target's
//! operating system is iOS.

use std::path::{Path, PathBuf};

use lilac_error::{closest, codes, Diagnostic};
use lilac_span::Span;

use super::{list, spanned_value, Reader, Setting, Spanned};
use lilac_toml::{Value, ValueKind};

/// `ios.devices`' words.
pub const DEVICES: &[&str] = &["iphone", "ipad", "universal"];
/// `ios.orientations`' words.
pub const ORIENTATIONS: &[&str] = &["landscape", "portrait", "portrait-upside-down"];

/// The devices an app is for (`UIDeviceFamily`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Devices {
    /// iPhone only.
    Iphone,
    /// iPad only.
    Ipad,
    /// Both.
    #[default]
    Universal,
}

impl Devices {
    fn parse(word: &str) -> Option<Self> {
        match word {
            "iphone" => Some(Self::Iphone),
            "ipad" => Some(Self::Ipad),
            "universal" => Some(Self::Universal),
            _ => None,
        }
    }

    /// `UIDeviceFamily`'s numbers: 1 is iPhone, 2 is iPad.
    #[must_use]
    pub fn families(self) -> &'static [u8] {
        match self {
            Self::Iphone => &[1],
            Self::Ipad => &[2],
            Self::Universal => &[1, 2],
        }
    }
}

/// A way an app may be held (`UISupportedInterfaceOrientations`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Orientation {
    /// Either landscape side.
    Landscape,
    /// Upright.
    Portrait,
    /// Upside down (iPad only; iPhones ignore it).
    PortraitUpsideDown,
}

impl Orientation {
    fn parse(word: &str) -> Option<Self> {
        match word {
            "landscape" => Some(Self::Landscape),
            "portrait" => Some(Self::Portrait),
            "portrait-upside-down" => Some(Self::PortraitUpsideDown),
            _ => None,
        }
    }

    /// The `UIInterfaceOrientation…` names it stands for.
    #[must_use]
    pub fn plist_names(self) -> &'static [&'static str] {
        match self {
            Self::Landscape => &[
                "UIInterfaceOrientationLandscapeLeft",
                "UIInterfaceOrientationLandscapeRight",
            ],
            Self::Portrait => &["UIInterfaceOrientationPortrait"],
            Self::PortraitUpsideDown => &["UIInterfaceOrientationPortraitUpsideDown"],
        }
    }
}

/// `[ios]` as the manifest writes it: each setting it gives that has a
/// right value.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IosManifest {
    /// `ios.bundle-id`.
    pub bundle_id: Option<Spanned<String>>,
    /// `ios.display-name`.
    pub display_name: Option<Spanned<String>>,
    /// `ios.version`.
    pub version: Option<Spanned<String>>,
    /// `ios.build-number`.
    pub build_number: Option<Spanned<String>>,
    /// `ios.minimum-version`.
    pub minimum_version: Option<Spanned<String>>,
    /// `ios.devices`.
    pub devices: Option<Spanned<Devices>>,
    /// `ios.orientations`.
    pub orientations: Option<Spanned<Vec<Orientation>>>,
    /// `ios.icon`, as written.
    pub icon: Option<Spanned<PathBuf>>,
    /// `ios.resources`, as written.
    pub resources: Option<Spanned<Vec<PathBuf>>>,
    /// `ios.frameworks`.
    pub frameworks: Option<Spanned<Vec<String>>>,
    /// `ios.embed`, as written.
    pub embed: Option<Spanned<Vec<PathBuf>>>,
    /// `ios.link-args`.
    pub link_args: Option<Spanned<Vec<String>>>,
    /// `ios.team`.
    pub team: Option<Spanned<String>>,
    /// `ios.identity`.
    pub identity: Option<Spanned<String>>,
    /// `ios.profile`, as written.
    pub profile: Option<Spanned<PathBuf>>,
    /// `ios.entitlements`, as written.
    pub entitlements: Option<Spanned<PathBuf>>,
    /// `ios.device`.
    pub device: Option<Spanned<String>>,
    /// `ios.info`'s keys that have a right value, in the file's order.
    pub info: Vec<(String, InfoValue)>,
}

/// The value of an `Info.plist` key of `ios.info`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InfoValue {
    /// `<string>`.
    Text(String),
    /// `<true/>` or `<false/>`.
    Bool(bool),
    /// An `<array>` of `<string>`s.
    Texts(Vec<String>),
}

/// The `Info.plist` keys an iOS build writes, which `ios.info` may not
/// give, each with the `[ios]` setting that decides it, if one does.
pub const WRITTEN_INFO: &[(&str, Option<&str>)] = &[
    ("CFBundleDevelopmentRegion", None),
    ("CFBundleDisplayName", Some("display-name")),
    ("CFBundleExecutable", None),
    ("CFBundleIcons", Some("icon")),
    ("CFBundleIcons~ipad", Some("icon")),
    ("CFBundleIdentifier", Some("bundle-id")),
    ("CFBundleInfoDictionaryVersion", None),
    ("CFBundleName", None),
    ("CFBundlePackageType", None),
    ("CFBundleShortVersionString", Some("version")),
    ("CFBundleSupportedPlatforms", None),
    ("CFBundleVersion", Some("build-number")),
    ("DTCompiler", None),
    ("DTPlatformBuild", None),
    ("DTPlatformName", None),
    ("DTPlatformVersion", None),
    ("DTSDKBuild", None),
    ("DTSDKName", None),
    ("DTXcode", None),
    ("DTXcodeBuild", None),
    ("LSRequiresIPhoneOS", None),
    ("MinimumOSVersion", Some("minimum-version")),
    ("UIDeviceFamily", Some("devices")),
    ("UILaunchScreen", None),
    ("UIRequiredDeviceCapabilities", None),
    ("UIRequiresFullScreen", None),
    ("UIStatusBarHidden", None),
    ("UISupportedInterfaceOrientations", Some("orientations")),
    (
        "UISupportedInterfaceOrientations~ipad",
        Some("orientations"),
    ),
];

/// `[ios]` resolved: the defaults filled in, paths joined to the
/// manifest's folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ios {
    /// The bundle identifier, when given (an iOS build needs one).
    pub bundle_id: Option<String>,
    /// The name under the icon, when given (else the program's name).
    pub display_name: Option<String>,
    /// `CFBundleShortVersionString`.
    pub version: String,
    /// `CFBundleVersion`.
    pub build_number: String,
    /// `MinimumOSVersion`, and the link's deployment target.
    pub minimum_version: String,
    /// `UIDeviceFamily`.
    pub devices: Devices,
    /// `UISupportedInterfaceOrientations`.
    pub orientations: Vec<Orientation>,
    /// The icon's PNG.
    pub icon: Option<PathBuf>,
    /// Copied into the bundle.
    pub resources: Vec<PathBuf>,
    /// Linked with `-framework`.
    pub frameworks: Vec<String>,
    /// Copied into `Frameworks/` and signed.
    pub embed: Vec<PathBuf>,
    /// More linker arguments for iOS.
    pub link_args: Vec<String>,
    /// The signing team.
    pub team: Option<String>,
    /// The `codesign` identity of a device build.
    pub identity: String,
    /// The provisioning profile, when given.
    pub profile: Option<PathBuf>,
    /// The entitlements, when given.
    pub entitlements: Option<PathBuf>,
    /// The device `lilac run` installs on.
    pub device: Option<String>,
    /// More `Info.plist` keys.
    pub info: Vec<(String, InfoValue)>,
}

impl Default for Ios {
    fn default() -> Self {
        Self {
            bundle_id: None,
            display_name: None,
            version: "1.0".to_owned(),
            build_number: "1".to_owned(),
            minimum_version: "15.0".to_owned(),
            devices: Devices::Universal,
            orientations: vec![Orientation::Landscape],
            icon: None,
            resources: Vec::new(),
            frameworks: Vec::new(),
            embed: Vec::new(),
            link_args: Vec::new(),
            team: None,
            identity: "Apple Development".to_owned(),
            profile: None,
            entitlements: None,
            device: None,
            info: Vec::new(),
        }
    }
}

impl Ios {
    /// `manifest` over the defaults, its paths joined to `dir`.
    #[must_use]
    pub fn resolve(manifest: &IosManifest, dir: &Path) -> Self {
        let defaults = Self::default();
        let paths = |spanned: Option<&Spanned<Vec<PathBuf>>>| {
            spanned_value(spanned)
                .unwrap_or_default()
                .iter()
                .map(|path| dir.join(path))
                .collect()
        };
        let path = |spanned: Option<&Spanned<PathBuf>>| spanned_value(spanned).map(|p| dir.join(p));
        Self {
            bundle_id: spanned_value(manifest.bundle_id.as_ref()),
            display_name: spanned_value(manifest.display_name.as_ref()),
            version: spanned_value(manifest.version.as_ref()).unwrap_or(defaults.version),
            build_number: spanned_value(manifest.build_number.as_ref())
                .unwrap_or(defaults.build_number),
            minimum_version: spanned_value(manifest.minimum_version.as_ref())
                .unwrap_or(defaults.minimum_version),
            devices: spanned_value(manifest.devices.as_ref()).unwrap_or(defaults.devices),
            orientations: spanned_value(manifest.orientations.as_ref())
                .unwrap_or(defaults.orientations),
            icon: path(manifest.icon.as_ref()),
            resources: paths(manifest.resources.as_ref()),
            frameworks: spanned_value(manifest.frameworks.as_ref()).unwrap_or_default(),
            embed: paths(manifest.embed.as_ref()),
            link_args: spanned_value(manifest.link_args.as_ref()).unwrap_or_default(),
            team: spanned_value(manifest.team.as_ref()),
            identity: spanned_value(manifest.identity.as_ref()).unwrap_or(defaults.identity),
            profile: path(manifest.profile.as_ref()),
            entitlements: path(manifest.entitlements.as_ref()),
            device: spanned_value(manifest.device.as_ref()),
            info: manifest.info.clone(),
        }
    }
}

/// A read value with the span it is written at.
fn spanned<T>(value: Option<T>, span: Span) -> Option<Spanned<T>> {
    value.map(|value| Spanned { value, span })
}

/// Whether `id` is a bundle identifier: two or more parts joined by `.`,
/// each letters, digits and `-`.
#[must_use]
pub fn is_bundle_id(id: &str) -> bool {
    let parts: Vec<&str> = id.split('.').collect();
    parts.len() >= 2
        && parts.iter().all(|part| {
            !part.is_empty() && part.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        })
}

/// Whether `version` is one to three numbers joined by `.`.
#[must_use]
pub fn is_version(version: &str) -> bool {
    let parts: Vec<&str> = version.split('.').collect();
    (1..=3).contains(&parts.len())
        && parts
            .iter()
            .all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_digit()))
}

impl Reader<'_> {
    /// One key of `[ios]`.
    pub(super) fn ios_setting(&mut self, setting: &Setting, name: &str, value: &Value) {
        let span = value.span;
        match setting.key {
            "bundle-id" => {
                let read = self.bundle_id(name, value);
                self.manifest.ios.bundle_id = spanned(read, span);
            }
            "display-name" => {
                let read = self.text(name, value);
                self.manifest.ios.display_name = spanned(read, span);
            }
            "version" => {
                let read = self.version(name, value);
                self.manifest.ios.version = spanned(read, span);
            }
            "build-number" => {
                let read = self.version(name, value);
                self.manifest.ios.build_number = spanned(read, span);
            }
            "minimum-version" => {
                let read = self.version(name, value);
                self.manifest.ios.minimum_version = spanned(read, span);
            }
            "devices" => {
                let read = self
                    .choice(name, value, DEVICES)
                    .and_then(|word| Devices::parse(&word));
                self.manifest.ios.devices = spanned(read, span);
            }
            "orientations" => {
                let read = self.choices(name, value, ORIENTATIONS).map(|words| {
                    words
                        .iter()
                        .filter_map(|word| Orientation::parse(word))
                        .collect()
                });
                self.manifest.ios.orientations = spanned(read, span);
            }
            "icon" => {
                let read = self.file(name, value);
                self.manifest.ios.icon = spanned(read, span);
            }
            "resources" => {
                let read = self.paths(name, value);
                self.manifest.ios.resources = spanned(read, span);
            }
            "frameworks" => {
                let read = self.strings(name, value);
                self.manifest.ios.frameworks = spanned(read, span);
            }
            "embed" => {
                let read = self.paths(name, value);
                self.manifest.ios.embed = spanned(read, span);
            }
            "link-args" => {
                let read = self.strings(name, value);
                self.manifest.ios.link_args = spanned(read, span);
            }
            "team" => {
                let read = self.text(name, value);
                self.manifest.ios.team = spanned(read, span);
            }
            "identity" => {
                let read = self.text(name, value);
                self.manifest.ios.identity = spanned(read, span);
            }
            "profile" => {
                let read = self.file(name, value);
                self.manifest.ios.profile = spanned(read, span);
            }
            "entitlements" => {
                let read = self.file(name, value);
                self.manifest.ios.entitlements = spanned(read, span);
            }
            "device" => {
                let read = self.text(name, value);
                self.manifest.ios.device = spanned(read, span);
            }
            "info" => self.info(name, value),
            _ => unreachable!("every setting is read: {name}"),
        }
    }

    /// The `Info.plist` keys of `ios.info`. The build writes some keys
    /// itself ([`WRITTEN_INFO`]), and one key cannot be there twice.
    fn info(&mut self, setting: &str, value: &Value) {
        let ValueKind::Table(table) = &value.kind else {
            self.wrong_type(setting, "a table of `Info.plist` keys", value);
            return;
        };
        for entry in &table.entries {
            let key = &entry.key;
            if let Some((_, decided_by)) = WRITTEN_INFO.iter().find(|(name, _)| name == key) {
                let diagnostic =
                    Diagnostic::error(codes::E076, format!("the build writes `{key}` itself"))
                        .label(entry.key_span, true, "");
                self.diags.emit(match decided_by {
                    Some(name) => diagnostic.help(format!("set `ios.{name}` instead")),
                    None => diagnostic.help("remove it"),
                });
                continue;
            }
            let name = format!("{setting}.{key}");
            let read = match &entry.value.kind {
                ValueKind::String(text) => Some(InfoValue::Text(text.clone())),
                ValueKind::Bool(flag) => Some(InfoValue::Bool(*flag)),
                ValueKind::Array(_) => self.strings(&name, &entry.value).map(InfoValue::Texts),
                ValueKind::Table(_) => {
                    self.wrong_type(
                        &name,
                        "a string, a boolean or an array of strings",
                        &entry.value,
                    );
                    None
                }
            };
            if let Some(read) = read {
                self.manifest.ios.info.push((key.clone(), read));
            }
        }
    }

    /// A string that is not empty.
    pub(super) fn text(&mut self, setting: &str, value: &Value) -> Option<String> {
        let text = self.string(setting, value)?;
        if text.is_empty() {
            self.empty(setting, "text", value);
            return None;
        }
        Some(text)
    }

    fn bundle_id(&mut self, setting: &str, value: &Value) -> Option<String> {
        let id = self.string(setting, value)?;
        if is_bundle_id(&id) {
            return Some(id);
        }
        self.diags.emit(
            Diagnostic::error(codes::E076, format!("invalid bundle identifier `{id}`"))
                .label(value.span, true, "")
                .note("a bundle identifier is reverse-DNS, such as `com.example.game`: two or more parts joined by `.`, each letters, digits and `-`"),
        );
        None
    }

    fn version(&mut self, setting: &str, value: &Value) -> Option<String> {
        let version = self.string(setting, value)?;
        if is_version(&version) {
            return Some(version);
        }
        self.diags.emit(
            Diagnostic::error(codes::E076, format!("invalid version `{version}`"))
                .label(value.span, true, "")
                .note(format!(
                    "`{setting}` is one to three numbers joined by `.`, such as \"1.2\""
                )),
        );
        None
    }

    /// One of `words`.
    pub(super) fn choice(
        &mut self,
        setting: &str,
        value: &Value,
        words: &[&str],
    ) -> Option<String> {
        let word = self.string(setting, value)?;
        if words.contains(&word.as_str()) {
            return Some(word);
        }
        self.not_a_choice(setting, &word, value, words);
        None
    }

    /// An array of `words`, each at most once.
    fn choices(&mut self, setting: &str, value: &Value, words: &[&str]) -> Option<Vec<String>> {
        let ValueKind::Array(items) = &value.kind else {
            self.wrong_type(setting, "an array of strings", value);
            return None;
        };
        let mut chosen: Vec<String> = Vec::with_capacity(items.len());
        let mut failed = false;
        for item in items {
            let ValueKind::String(word) = &item.kind else {
                self.wrong_type(setting, "an array of strings", item);
                return None;
            };
            if !words.contains(&word.as_str()) {
                self.not_a_choice(setting, word, item, words);
                failed = true;
            } else if chosen.contains(word) {
                self.diags.emit(
                    Diagnostic::error(codes::E076, format!("`{word}` is listed twice"))
                        .label(item.span, true, ""),
                );
                failed = true;
            } else {
                chosen.push(word.clone());
            }
        }
        if chosen.is_empty() && !failed {
            self.empty_array(setting, value);
            return None;
        }
        (!failed).then_some(chosen)
    }

    fn not_a_choice(&mut self, setting: &str, word: &str, value: &Value, words: &[&str]) {
        let mut diagnostic =
            Diagnostic::error(codes::E076, format!("`{setting}` does not take `{word}`"))
                .label(value.span, true, "");
        match (
            closest(word, words.iter().copied()),
            self.inner(value, word),
        ) {
            (Some(near), Some(inner)) => diagnostic = diagnostic.suggest(inner, near),
            _ => diagnostic = diagnostic.note(format!("it takes {}", list(words))),
        }
        self.diags.emit(diagnostic);
    }

    fn empty_array(&mut self, setting: &str, value: &Value) {
        self.diags.emit(
            Diagnostic::error(codes::E076, format!("`{setting}` needs at least one entry"))
                .label(value.span, true, ""),
        );
    }

    /// A file the manifest's folder holds.
    pub(super) fn file(&mut self, setting: &str, value: &Value) -> Option<PathBuf> {
        let file = self.string(setting, value)?;
        if file.is_empty() {
            self.empty(setting, "a file", value);
            return None;
        }
        let file = PathBuf::from(file);
        self.exists(setting, &file, value).then_some(file)
    }

    /// An array of files and folders the manifest's folder holds.
    fn paths(&mut self, setting: &str, value: &Value) -> Option<Vec<PathBuf>> {
        let ValueKind::Array(items) = &value.kind else {
            self.wrong_type(setting, "an array of paths", value);
            return None;
        };
        let mut paths = Vec::with_capacity(items.len());
        let mut failed = false;
        for item in items {
            let ValueKind::String(text) = &item.kind else {
                self.wrong_type(setting, "an array of paths", item);
                return None;
            };
            if text.is_empty() {
                self.empty(setting, "a path", item);
                failed = true;
                continue;
            }
            let path = PathBuf::from(text);
            if self.exists(setting, &path, item) {
                paths.push(path);
            } else {
                failed = true;
            }
        }
        (!failed).then_some(paths)
    }

    /// Whether `path`, relative to the manifest, is a file or folder;
    /// `E076` at `value` when not.
    fn exists(&mut self, setting: &str, path: &Path, value: &Value) -> bool {
        let full = self.manifest.dir.join(path);
        let found = self.fs.list_dir(&full).is_ok()
            || full.parent().is_some_and(|parent| {
                self.fs.list_dir(parent).is_ok_and(|entries| {
                    entries
                        .iter()
                        .any(|entry| entry.file_name() == full.file_name())
                })
            });
        if !found {
            self.diags.emit(
                Diagnostic::error(codes::E076, format!("cannot find `{}`", path.display()))
                    .label(value.span, true, "")
                    .note(format!(
                        "`{setting}` is relative to the folder holding `lilac.toml`"
                    )),
            );
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundle_ids_and_versions() {
        for good in ["com.example.game", "a.b", "com.my-studio.Game2"] {
            assert!(is_bundle_id(good), "{good}");
        }
        for bad in [
            "game",
            "com..game",
            "com.example.",
            "com.ex ample",
            "com_x.y",
        ] {
            assert!(!is_bundle_id(bad), "{bad}");
        }
        for good in ["1", "1.0", "15.0.1"] {
            assert!(is_version(good), "{good}");
        }
        for bad in ["", "1.", "v1", "1.2.3.4", "1.x"] {
            assert!(!is_version(bad), "{bad}");
        }
    }

    #[test]
    fn devices_and_orientations_name_plist_values() {
        assert_eq!(Devices::default().families(), [1, 2]);
        assert_eq!(
            Devices::parse("ipad").map(Devices::families),
            Some(&[2][..])
        );
        for word in ORIENTATIONS {
            assert!(Orientation::parse(word).is_some(), "{word}");
        }
        for word in DEVICES {
            assert!(Devices::parse(word).is_some(), "{word}");
        }
        assert_eq!(Orientation::Landscape.plist_names().len(), 2);
    }
}
