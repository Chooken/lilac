//! iOS apps (`docs/ios-plan.md`): the link against Xcode's SDK, the `.app`
//! bundle, signing, and installing and launching it for `lilac run`.
//!
//! What a step decides is a pure function here (the link line, `Info.plist`,
//! which provisioning profile, the entitlements), unit-tested on any host.
//! What it does runs Apple's tools through `xcrun` (`actool`, `simctl`,
//! `devicectl`), `codesign` and `security`, so it needs a Mac with Xcode;
//! the link alone also works elsewhere given `SDKROOT`.

use std::ffi::OsString;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use lilac_driver::{LinkInfo, Target};
use lilac_manifest::{Devices, InfoValue, Ios};

/// The SDK a target builds against.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sdk {
    /// Its folder (`-syslibroot`).
    pub path: PathBuf,
    /// Its version, such as `18.2`.
    pub version: String,
    /// Its build, such as `22C146`, when known.
    pub build: Option<String>,
    /// Clang's runtime for the platform (`libclang_rt.ios.a`), which
    /// Objective-C's `@available` checks call (`__isPlatformVersionAtLeast`)
    /// and the C compiler driver would link: Xcode's, when found.
    pub runtime: Option<PathBuf>,
}

/// The Xcode that builds, for `Info.plist`'s `DT*` keys.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Xcode {
    /// `DTXcode`, such as `1620`.
    pub version: Option<String>,
    /// `DTXcodeBuild`, such as `16C5032a`.
    pub build: Option<String>,
}

/// xcrun's name of the target's SDK: `iphoneos` or `iphonesimulator`.
#[must_use]
pub fn sdk_name(target: Target) -> &'static str {
    if target.is_simulator() {
        "iphonesimulator"
    } else {
        "iphoneos"
    }
}

/// `CFBundleSupportedPlatforms`' name of the target.
fn platform_name(target: Target) -> &'static str {
    if target.is_simulator() {
        "iPhoneSimulator"
    } else {
        "iPhoneOS"
    }
}

/// Finds the SDK: `SDKROOT` (its version from the folder's name,
/// `iPhoneOS18.2.sdk`), else `xcrun --sdk <name>`.
pub fn find_sdk(target: Target) -> Result<Sdk, String> {
    let name = sdk_name(target);
    if let Some(root) = std::env::var_os("SDKROOT").filter(|root| !root.is_empty()) {
        let path = PathBuf::from(root);
        let version = path
            .file_name()
            .and_then(|file| version_in(&file.to_string_lossy()))
            .ok_or_else(|| {
                format!(
                    "SDKROOT is {}, whose name has no version (`iPhoneOS18.2.sdk`)",
                    path.display()
                )
            })?;
        return Ok(Sdk {
            path,
            version,
            build: None,
            runtime: None,
        });
    }
    let ask = |what: &str| xcrun(&["--sdk", name, what]);
    let path = ask("--show-sdk-path").map_err(|err| {
        format!("cannot find the {name} SDK ({err}); install Xcode, or set SDKROOT to the SDK")
    })?;
    let runtime = xcrun(&["--sdk", name, "clang", "-print-resource-dir"])
        .ok()
        .map(|dir| {
            let file = if target.is_simulator() {
                "libclang_rt.iossim.a"
            } else {
                "libclang_rt.ios.a"
            };
            PathBuf::from(dir).join("lib").join("darwin").join(file)
        })
        .filter(|file| file.is_file());
    Ok(Sdk {
        path: PathBuf::from(path),
        version: ask("--show-sdk-version")?,
        build: ask("--show-sdk-build-version").ok(),
        runtime,
    })
}

/// The `18.2` in `iPhoneOS18.2.sdk`.
fn version_in(name: &str) -> Option<String> {
    let start = name.find(|c: char| c.is_ascii_digit())?;
    let version: String = name[start..]
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    let version = version.trim_end_matches('.');
    (!version.is_empty()).then(|| version.to_owned())
}

/// The Xcode in use, from `xcodebuild -version` (`Xcode 16.2` and
/// `Build version 16C5032a`).
pub fn find_xcode() -> Xcode {
    let Ok(text) = run_text("xcodebuild", &["-version"]) else {
        return Xcode::default();
    };
    parse_xcode(&text)
}

fn parse_xcode(text: &str) -> Xcode {
    let mut xcode = Xcode::default();
    for line in text.lines() {
        if let Some(version) = line.strip_prefix("Xcode ") {
            // `16.2` is `1620`; `16.2.1` is `1621`.
            let mut parts = version.trim().split('.');
            let major = parts.next().unwrap_or("0");
            let minor = parts.next().unwrap_or("0");
            let patch = parts.next().unwrap_or("0");
            xcode.version = Some(format!("{major:0>2}{minor}{patch}"));
        } else if let Some(build) = line.strip_prefix("Build version ") {
            xcode.build = Some(build.trim().to_owned());
        }
    }
    xcode
}

/// The arguments for linking an iOS executable with the sysroot's `lld`
/// against `sdk`: libSystem, libobjc and the frameworks, the deployment
/// target, `@executable_path/Frameworks` for what the app embeds, and
/// last Clang's runtime. `{sdk}` in an `ios.link-args` entry is the SDK's
/// name (`iphoneos` or `iphonesimulator`), so one setting names the right
/// library for the device and the Simulator.
#[must_use]
pub fn link_args(
    info: &LinkInfo,
    target: Target,
    sdk: &Sdk,
    ios: &Ios,
    objects: &[PathBuf],
    exe: &Path,
    link_args: &[String],
) -> Vec<OsString> {
    let arch = if target.arch.as_str() == "aarch64" {
        "arm64"
    } else {
        target.arch.as_str()
    };
    let platform = if target.is_simulator() {
        "ios-simulator"
    } else {
        "ios"
    };
    let mut args: Vec<OsString> = vec!["-flavor".into(), info.flavor.lld_flavor().into()];
    args.extend(objects.iter().map(OsString::from));
    args.extend(["-arch".into(), arch.into()]);
    args.extend([
        "-platform_version".into(),
        platform.into(),
        ios.minimum_version.clone().into(),
        sdk.version.clone().into(),
    ]);
    args.extend(["-syslibroot".into(), sdk.path.clone().into()]);
    args.extend(["-lSystem".into(), "-lobjc".into()]);
    for framework in &ios.frameworks {
        args.extend(["-framework".into(), framework.into()]);
    }
    args.extend(["-rpath".into(), "@executable_path/Frameworks".into()]);
    args.push("-dead_strip_dylibs".into());
    args.extend(["-e".into(), format!("_{}", info.entry_symbol).into()]);
    args.extend(["-o".into(), exe.into()]);
    let name = sdk_name(target);
    args.extend(
        ios.link_args
            .iter()
            .map(|arg| OsString::from(arg.replace("{sdk}", name))),
    );
    args.extend(link_args.iter().map(OsString::from));
    if let Some(runtime) = &sdk.runtime {
        args.push(runtime.into());
    }
    args
}

/// What `Info.plist` says.
pub struct PlistFacts<'a> {
    /// The executable's (and the program's) name.
    pub name: &'a str,
    /// The bundle identifier.
    pub bundle_id: &'a str,
    /// The settings.
    pub ios: &'a Ios,
    /// The target.
    pub target: &'a Target,
    /// The SDK.
    pub sdk: &'a Sdk,
    /// The Xcode in use.
    pub xcode: &'a Xcode,
    /// Whether the bundle has an `AppIcon` (`Assets.car`).
    pub icon: bool,
}

/// The app's `Info.plist`.
#[must_use]
pub fn info_plist(facts: &PlistFacts<'_>) -> String {
    let ios = facts.ios;
    let display = ios.display_name.as_deref().unwrap_or(facts.name);
    let sdk_name = sdk_name(*facts.target);
    let mut dict = Plist::default();
    dict.string("CFBundleDevelopmentRegion", "en");
    dict.string("CFBundleDisplayName", display);
    dict.string("CFBundleExecutable", facts.name);
    dict.string("CFBundleIdentifier", facts.bundle_id);
    dict.string("CFBundleInfoDictionaryVersion", "6.0");
    dict.string("CFBundleName", facts.name);
    dict.string("CFBundlePackageType", "APPL");
    dict.string("CFBundleShortVersionString", &ios.version);
    dict.strings(
        "CFBundleSupportedPlatforms",
        &[platform_name(*facts.target)],
    );
    dict.string("CFBundleVersion", &ios.build_number);
    dict.string("DTCompiler", "com.apple.compilers.llvm.clang.1_0");
    if let Some(build) = &facts.sdk.build {
        dict.string("DTPlatformBuild", build);
        dict.string("DTSDKBuild", build);
    }
    dict.string("DTPlatformName", sdk_name);
    dict.string("DTPlatformVersion", &facts.sdk.version);
    dict.string("DTSDKName", &format!("{sdk_name}{}", facts.sdk.version));
    if let Some(version) = &facts.xcode.version {
        dict.string("DTXcode", version);
    }
    if let Some(build) = &facts.xcode.build {
        dict.string("DTXcodeBuild", build);
    }
    dict.boolean("LSRequiresIPhoneOS", true);
    dict.string("MinimumOSVersion", &ios.minimum_version);
    if facts.icon {
        dict.raw(&format!(
            "<key>CFBundleIcons</key>\n<dict>\n{}</dict>\n<key>CFBundleIcons~ipad</key>\n<dict>\n{}</dict>",
            primary_icon(&["AppIcon60x60"]),
            primary_icon(&["AppIcon60x60", "AppIcon76x76"]),
        ));
    }
    let families: Vec<String> = ios.devices.families().iter().map(u8::to_string).collect();
    dict.integers("UIDeviceFamily", &families);
    // No launch storyboard: an empty `UILaunchScreen` runs the app at the
    // screen's size (without one, iOS letterboxes it).
    dict.raw("<key>UILaunchScreen</key>\n<dict/>");
    dict.strings("UIRequiredDeviceCapabilities", &["arm64"]);
    // A game keeps the whole screen: no iPad split view, which would also
    // need every orientation.
    dict.boolean("UIRequiresFullScreen", true);
    dict.boolean("UIStatusBarHidden", true);
    let orientations: Vec<&str> = ios
        .orientations
        .iter()
        .flat_map(|orientation| orientation.plist_names().iter().copied())
        .collect();
    let phone: Vec<&str> = orientations
        .iter()
        .copied()
        .filter(|name| *name != "UIInterfaceOrientationPortraitUpsideDown")
        .collect();
    if ios.devices != Devices::Ipad {
        let phone = if phone.is_empty() {
            &orientations
        } else {
            &phone
        };
        dict.strings("UISupportedInterfaceOrientations", phone);
    }
    if ios.devices != Devices::Iphone {
        dict.strings("UISupportedInterfaceOrientations~ipad", &orientations);
    }
    for (key, value) in &ios.info {
        match value {
            InfoValue::Text(text) => dict.string(key, text),
            InfoValue::Bool(flag) => dict.boolean(key, *flag),
            InfoValue::Texts(texts) => {
                let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
                dict.strings(key, &texts);
            }
        }
    }
    dict.document()
}

fn primary_icon(files: &[&str]) -> String {
    let mut inner = Plist::default();
    inner.strings("CFBundleIconFiles", files);
    inner.string("CFBundleIconName", "AppIcon");
    format!(
        "<key>CFBundlePrimaryIcon</key>\n<dict>\n{}</dict>\n",
        inner.body
    )
}

/// An XML property list's dictionary, written key by key.
#[derive(Default)]
struct Plist {
    body: String,
}

impl Plist {
    fn key(&mut self, key: &str) {
        let _ = writeln!(self.body, "<key>{}</key>", escape(key));
    }

    fn string(&mut self, key: &str, value: &str) {
        self.key(key);
        let _ = writeln!(self.body, "<string>{}</string>", escape(value));
    }

    fn boolean(&mut self, key: &str, value: bool) {
        self.key(key);
        self.body
            .push_str(if value { "<true/>\n" } else { "<false/>\n" });
    }

    fn strings(&mut self, key: &str, values: &[&str]) {
        self.key(key);
        self.body.push_str("<array>\n");
        for value in values {
            let _ = writeln!(self.body, "<string>{}</string>", escape(value));
        }
        self.body.push_str("</array>\n");
    }

    fn integers(&mut self, key: &str, values: &[String]) {
        self.key(key);
        self.body.push_str("<array>\n");
        for value in values {
            let _ = writeln!(self.body, "<integer>{value}</integer>");
        }
        self.body.push_str("</array>\n");
    }

    fn raw(&mut self, xml: &str) {
        self.body.push_str(xml);
        self.body.push('\n');
    }

    fn document(&self) -> String {
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
             <plist version=\"1.0\">\n<dict>\n{}</dict>\n</plist>\n",
            self.body
        )
    }
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn unescape(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

/// A provisioning profile, as `security cms -D` decodes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Profile {
    /// The file.
    pub path: PathBuf,
    /// Its `Name`.
    pub name: String,
    /// `TeamIdentifier`'s first entry.
    pub team: String,
    /// `Entitlements`' `application-identifier`: `TEAM.com.example.game`,
    /// or a wildcard `TEAM.*` or `TEAM.com.example.*`.
    pub app_id: String,
    /// `ExpirationDate`, as written (`2027-01-01T00:00:00Z`).
    pub expires: String,
    /// The XML of its `Entitlements` dictionary.
    pub entitlements: String,
}

impl Profile {
    /// Reads a decoded profile's XML.
    #[must_use]
    pub fn parse(path: PathBuf, xml: &str) -> Option<Self> {
        let entitlements = dict_after(xml, "Entitlements")?;
        Some(Self {
            path,
            name: string_after(xml, "Name").unwrap_or_default(),
            team: array_first(xml, "TeamIdentifier")?,
            app_id: string_after(&entitlements, "application-identifier")?,
            expires: tag_after(xml, "ExpirationDate", "date")?,
            entitlements,
        })
    }

    /// How well it covers `team.bundle_id`: `None` when it does not, else
    /// the length of its fixed part (so an exact identifier beats
    /// `TEAM.com.example.*`, which beats `TEAM.*`).
    #[must_use]
    pub fn covers(&self, team: Option<&str>, bundle_id: &str) -> Option<usize> {
        if team.is_some_and(|team| team != self.team) {
            return None;
        }
        let wanted = format!("{}.{bundle_id}", self.team);
        if self.app_id == wanted {
            return Some(usize::MAX);
        }
        let prefix = self.app_id.strip_suffix('*')?;
        wanted.starts_with(prefix).then_some(prefix.len())
    }

    /// The entitlements as a property list file.
    #[must_use]
    pub fn entitlements_plist(&self) -> String {
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
             <plist version=\"1.0\">\n{}\n</plist>\n",
            self.entitlements
        )
    }
}

/// The best unexpired profile for `team.bundle_id` (`now` as
/// `YYYY-MM-DDTHH:MM:SSZ`), latest expiry first among equals.
#[must_use]
pub fn choose_profile<'a>(
    profiles: &'a [Profile],
    team: Option<&str>,
    bundle_id: &str,
    now: &str,
) -> Option<&'a Profile> {
    profiles
        .iter()
        .filter(|profile| profile.expires.as_str() > now)
        .filter_map(|profile| Some((profile.covers(team, bundle_id)?, profile)))
        .max_by(|(a, pa), (b, pb)| a.cmp(b).then_with(|| pa.expires.cmp(&pb.expires)))
        .map(|(_, profile)| profile)
}

/// The text of the element following `<key>key</key>`, when it is
/// `<tag>…</tag>`.
fn tag_after(xml: &str, key: &str, tag: &str) -> Option<String> {
    let after = after_key(xml, key)?;
    let open = format!("<{tag}>");
    let rest = after.trim_start().strip_prefix(&open)?;
    let end = rest.find(&format!("</{tag}>"))?;
    Some(unescape(&rest[..end]))
}

fn string_after(xml: &str, key: &str) -> Option<String> {
    tag_after(xml, key, "string")
}

/// The first `<string>` of the `<array>` after `key`.
fn array_first(xml: &str, key: &str) -> Option<String> {
    let after = after_key(xml, key)?;
    let rest = after.trim_start().strip_prefix("<array>")?;
    let rest = rest.trim_start().strip_prefix("<string>")?;
    let end = rest.find("</string>")?;
    Some(unescape(&rest[..end]))
}

/// The whole `<dict>…</dict>` after `key`, nested ones included.
fn dict_after(xml: &str, key: &str) -> Option<String> {
    let after = after_key(xml, key)?.trim_start();
    if !after.starts_with("<dict>") {
        return None;
    }
    let mut depth = 0usize;
    let mut at = 0;
    while at < after.len() {
        let rest = &after[at..];
        if rest.starts_with("<dict>") {
            depth += 1;
            at += "<dict>".len();
        } else if rest.starts_with("</dict>") {
            depth -= 1;
            at += "</dict>".len();
            if depth == 0 {
                return Some(after[..at].to_owned());
            }
        } else {
            at += rest.chars().next().map_or(1, char::len_utf8);
        }
    }
    None
}

/// The text after the first top-level-looking `<key>key</key>`.
fn after_key<'a>(xml: &'a str, key: &str) -> Option<&'a str> {
    let marker = format!("<key>{key}</key>");
    let at = xml.find(&marker)?;
    Some(&xml[at + marker.len()..])
}

/// `now` as `YYYY-MM-DDTHH:MM:SSZ`, the form a profile's dates take.
#[must_use]
pub fn iso_now() -> String {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    iso_time(seconds)
}

/// Seconds since 1970 as `YYYY-MM-DDTHH:MM:SSZ` (Howard Hinnant's
/// `civil_from_days`).
fn iso_time(seconds: u64) -> String {
    let days = i64::try_from(seconds / 86_400).unwrap_or(0);
    let rest = seconds % 86_400;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let mp = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rest / 3600,
        rest / 60 % 60,
        rest % 60
    )
}

// What runs Apple's tools.

/// Runs `program` and returns its standard output, trimmed.
fn run_text(program: &str, args: &[&str]) -> Result<String, String> {
    let output = Command::new(program)
        .args(args)
        .output()
        .map_err(|err| format!("cannot run `{program}`: {err}"))?;
    if !output.status.success() {
        return Err(format!(
            "`{program} {}` failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

fn xcrun(args: &[&str]) -> Result<String, String> {
    run_text("xcrun", args)
}

/// Runs a command whose output is only shown when it fails.
fn run_quiet(program: &str, args: &[OsString]) -> Result<(), String> {
    let output = Command::new(program)
        .args(args)
        .output()
        .map_err(|err| format!("cannot run `{program}`: {err}"))?;
    if output.status.success() {
        return Ok(());
    }
    let mut message = String::from_utf8_lossy(&output.stderr).into_owned();
    message.push_str(&String::from_utf8_lossy(&output.stdout));
    Err(format!(
        "{} failed ({})\n{}",
        crate::link::render(Path::new(program), args),
        output.status,
        message.trim_end()
    ))
}

/// What [`bundle`] needs.
pub struct Bundle<'a> {
    /// The program's name.
    pub name: &'a str,
    /// The settings.
    pub ios: &'a Ios,
    /// The target.
    pub target: &'a Target,
    /// The SDK linked against.
    pub sdk: &'a Sdk,
    /// The `.app` folder, which already holds the linked executable.
    pub app: &'a Path,
    /// A folder for the build's own files (the asset catalog, the
    /// entitlements).
    pub work: &'a Path,
}

/// The `.app` a target's executable goes in: `<mode dir>/<name>.app`.
#[must_use]
pub fn app_dir(exe: &Path, name: &str) -> PathBuf {
    exe.parent()
        .unwrap_or(Path::new("."))
        .join(format!("{name}.app"))
}

/// The bundle identifier, or the error to print without one.
pub fn bundle_id(ios: &Ios) -> Result<&str, String> {
    ios.bundle_id.as_deref().ok_or_else(|| {
        "an iOS build needs a bundle identifier: set `bundle-id` under `[ios]` in lilac.toml, such as `bundle-id = \"com.example.game\"`".to_owned()
    })
}

/// Fills the `.app` around its executable (`Info.plist`, `PkgInfo`, the
/// icon, the resources, the embedded frameworks), then signs it.
pub fn bundle(bundle: &Bundle<'_>, step: &dyn Fn(&str, &str)) -> Result<(), String> {
    let (app, ios) = (bundle.app, bundle.ios);
    let bundle_id = bundle_id(ios)?;
    std::fs::create_dir_all(bundle.work)
        .map_err(|err| format!("cannot create {}: {err}", bundle.work.display()))?;
    let icon = match &ios.icon {
        Some(png) => {
            step("Compiling", "the app icon (actool)");
            compile_icon(bundle, png)?;
            true
        }
        None => false,
    };
    let xcode = find_xcode();
    let plist = info_plist(&PlistFacts {
        name: bundle.name,
        bundle_id,
        ios,
        target: bundle.target,
        sdk: bundle.sdk,
        xcode: &xcode,
        icon,
    });
    write(&app.join("Info.plist"), plist.as_bytes())?;
    write(&app.join("PkgInfo"), b"APPL????")?;
    for resource in &ios.resources {
        let name = resource
            .file_name()
            .ok_or_else(|| format!("{} has no name to copy as", resource.display()))?;
        copy_tree(resource, &app.join(name))?;
    }
    let frameworks = app.join("Frameworks");
    let mut embedded = Vec::new();
    for item in &ios.embed {
        let name = item
            .file_name()
            .ok_or_else(|| format!("{} has no name to embed as", item.display()))?;
        let to = frameworks.join(name);
        copy_tree(item, &to)?;
        embedded.push(to);
    }
    sign(bundle, bundle_id, &embedded, step)
}

/// `actool` compiles the PNG into `Assets.car` in the app.
fn compile_icon(bundle: &Bundle<'_>, png: &Path) -> Result<(), String> {
    let catalog = bundle.work.join("Assets.xcassets");
    let set = catalog.join("AppIcon.appiconset");
    std::fs::create_dir_all(&set)
        .map_err(|err| format!("cannot create {}: {err}", set.display()))?;
    write(
        &catalog.join("Contents.json"),
        br#"{ "info" : { "author" : "lilac", "version" : 1 } }"#,
    )?;
    std::fs::copy(png, set.join("icon.png"))
        .map_err(|err| format!("cannot copy {}: {err}", png.display()))?;
    write(
        &set.join("Contents.json"),
        br#"{
  "images" : [ { "filename" : "icon.png", "idiom" : "universal", "platform" : "ios", "size" : "1024x1024" } ],
  "info" : { "author" : "lilac", "version" : 1 }
}"#,
    )?;
    let mut args: Vec<OsString> = vec![
        "actool".into(),
        "--compile".into(),
        bundle.app.into(),
        "--platform".into(),
        sdk_name(*bundle.target).into(),
        "--minimum-deployment-target".into(),
        bundle.ios.minimum_version.clone().into(),
        "--app-icon".into(),
        "AppIcon".into(),
        "--output-partial-info-plist".into(),
        bundle.work.join("icon-info.plist").into(),
    ];
    for family in bundle.ios.devices.families() {
        args.extend([
            "--target-device".into(),
            if *family == 1 { "iphone" } else { "ipad" }.into(),
        ]);
    }
    args.push(catalog.into());
    run_quiet("xcrun", &args)
}

/// Signs the embedded frameworks, then the app: ad hoc for the
/// Simulator, else with the identity, the provisioning profile and its
/// entitlements.
fn sign(
    bundle: &Bundle<'_>,
    bundle_id: &str,
    embedded: &[PathBuf],
    step: &dyn Fn(&str, &str),
) -> Result<(), String> {
    let ios = bundle.ios;
    if bundle.target.is_simulator() {
        step("Signing", "for the Simulator (ad hoc)");
        for item in embedded {
            codesign("-", None, item)?;
        }
        return codesign("-", None, bundle.app);
    }
    let profile = match &ios.profile {
        Some(path) => read_profile(path)?,
        None => find_profile(ios.team.as_deref(), bundle_id)?,
    };
    step(
        "Signing",
        &format!(
            "with `{}` and profile `{}` ({})",
            ios.identity, profile.name, profile.app_id
        ),
    );
    std::fs::copy(&profile.path, bundle.app.join("embedded.mobileprovision"))
        .map_err(|err| format!("cannot copy {}: {err}", profile.path.display()))?;
    let entitlements = if let Some(path) = &ios.entitlements {
        path.clone()
    } else {
        let path = bundle.work.join(format!("{}.entitlements", bundle.name));
        write(&path, profile.entitlements_plist().as_bytes())?;
        path
    };
    for item in embedded {
        codesign(&ios.identity, None, item)?;
    }
    codesign(&ios.identity, Some(&entitlements), bundle.app)
}

fn codesign(identity: &str, entitlements: Option<&Path>, path: &Path) -> Result<(), String> {
    let mut args: Vec<OsString> = vec![
        "--force".into(),
        "--sign".into(),
        identity.into(),
        "--timestamp=none".into(),
    ];
    if let Some(entitlements) = entitlements {
        args.extend(["--entitlements".into(), entitlements.into()]);
    }
    args.push(path.into());
    run_quiet("codesign", &args).map_err(|err| {
        if err.contains("ambiguous") {
            format!("{err}\nhelp: more than one certificate matches `{identity}`: set `identity` under `[ios]` to one of `security find-identity -v -p codesigning`'s")
        } else if err.contains("no identity found") {
            format!("{err}\nhelp: no certificate matches `{identity}`: sign in to your Apple account in Xcode (Settings, Accounts) and create an Apple Development certificate")
        } else {
            err
        }
    })
}

/// Decodes a `.mobileprovision`.
fn read_profile(path: &Path) -> Result<Profile, String> {
    let path_text = path.to_string_lossy();
    let xml = run_text("security", &["cms", "-D", "-i", &path_text])?;
    Profile::parse(path.to_path_buf(), &xml).ok_or_else(|| {
        format!(
            "{} is not a provisioning profile Lilac can read",
            path.display()
        )
    })
}

/// The folders Xcode installs provisioning profiles in.
fn profile_dirs() -> Vec<PathBuf> {
    let Some(home) = std::env::var_os("HOME") else {
        return Vec::new();
    };
    let home = PathBuf::from(home);
    vec![
        home.join("Library/Developer/Xcode/UserData/Provisioning Profiles"),
        home.join("Library/MobileDevice/Provisioning Profiles"),
    ]
}

/// The installed profile [`choose_profile`] picks.
fn find_profile(team: Option<&str>, bundle_id: &str) -> Result<Profile, String> {
    let mut profiles = Vec::new();
    for dir in profile_dirs() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|ext| ext == "mobileprovision") {
                if let Ok(profile) = read_profile(&path) {
                    profiles.push(profile);
                }
            }
        }
    }
    choose_profile(&profiles, team, bundle_id, &iso_now())
        .cloned()
        .ok_or_else(|| {
            let team = team.map_or_else(String::new, |team| format!(" for team {team}"));
            format!(
                "no installed provisioning profile covers `{bundle_id}`{team}\n\
                 help: in Xcode, make any app with this bundle identifier, choose your team under Signing & Capabilities and run it once on the phone: that installs a profile. Or set `profile` under `[ios]` to a .mobileprovision"
            )
        })
}

/// Copies a file, or a folder and everything in it.
fn copy_tree(from: &Path, to: &Path) -> Result<(), String> {
    let meta =
        std::fs::metadata(from).map_err(|err| format!("cannot read {}: {err}", from.display()))?;
    if meta.is_dir() {
        std::fs::create_dir_all(to)
            .map_err(|err| format!("cannot create {}: {err}", to.display()))?;
        let entries = std::fs::read_dir(from)
            .map_err(|err| format!("cannot read {}: {err}", from.display()))?;
        for entry in entries {
            let entry = entry.map_err(|err| format!("cannot read {}: {err}", from.display()))?;
            copy_tree(&entry.path(), &to.join(entry.file_name()))?;
        }
        Ok(())
    } else {
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|err| format!("cannot create {}: {err}", parent.display()))?;
        }
        std::fs::copy(from, to)
            .map(|_| ())
            .map_err(|err| format!("cannot copy {}: {err}", from.display()))
    }
}

fn write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|err| format!("cannot create {}: {err}", parent.display()))?;
    }
    std::fs::write(path, bytes).map_err(|err| format!("cannot write {}: {err}", path.display()))
}

// Installing and launching (`lilac run`).

/// Installs the app and launches it, its output in this terminal until it
/// ends: in the Simulator (booting one when none is), else on the device.
pub fn install_and_launch(
    target: Target,
    ios: &Ios,
    app: &Path,
    step: &dyn Fn(&str, &str),
) -> Result<(), String> {
    let bundle_id = bundle_id(ios)?;
    let app_text = app.to_string_lossy().into_owned();
    if target.is_simulator() {
        let device = simulator(ios.device.as_deref(), step)?;
        step("Installing", &format!("on the Simulator ({device})"));
        xcrun(&["simctl", "install", &device, &app_text])?;
        step("Launching", bundle_id);
        return run_attached(
            "xcrun",
            &[
                "simctl",
                "launch",
                "--console-pty",
                "--terminate-running-process",
                &device,
                bundle_id,
            ],
        );
    }
    let device = match &ios.device {
        Some(device) => device.clone(),
        None => connected_device()?,
    };
    step("Installing", &format!("on device {device}"));
    xcrun(&[
        "devicectl",
        "device",
        "install",
        "app",
        "--device",
        &device,
        &app_text,
    ])?;
    step("Launching", bundle_id);
    run_attached(
        "xcrun",
        &[
            "devicectl",
            "device",
            "process",
            "launch",
            "--console",
            "--terminate-existing",
            "--device",
            &device,
            bundle_id,
        ],
    )
}

fn run_attached(program: &str, args: &[&str]) -> Result<(), String> {
    let status = Command::new(program)
        .args(args)
        .status()
        .map_err(|err| format!("cannot run `{program}`: {err}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!(
            "`{program} {}` ended with {status}",
            args.join(" ")
        ))
    }
}

/// The Simulator to use: `wanted` (a name or identifier), else a booted
/// one, else the first available iPhone, booted and shown.
fn simulator(wanted: Option<&str>, step: &dyn Fn(&str, &str)) -> Result<String, String> {
    let list = xcrun(&["simctl", "list", "devices", "available"])?;
    let devices = parse_simulators(&list);
    let chosen = match wanted {
        Some(wanted) => devices
            .iter()
            .find(|device| device.name == wanted || device.id == wanted)
            .ok_or_else(|| {
                format!(
                    "no available Simulator is `{wanted}`; `xcrun simctl list devices available` lists them"
                )
            })?,
        None => match devices.iter().find(|device| device.booted) {
            Some(device) => device,
            None => devices
                .iter()
                .find(|device| device.name.starts_with("iPhone"))
                .or_else(|| devices.first())
                .ok_or("no Simulator is installed: add one in Xcode (Settings, Components)")?,
        },
    };
    if !chosen.booted {
        step("Booting", &format!("the Simulator `{}`", chosen.name));
        xcrun(&["simctl", "boot", &chosen.id])?;
    }
    // Shows the Simulator's window; the app runs without it too.
    let _ = Command::new("open").args(["-a", "Simulator"]).status();
    Ok(chosen.id.clone())
}

/// One line of `simctl list devices`.
#[derive(Debug, PartialEq, Eq)]
struct Simulator {
    name: String,
    id: String,
    booted: bool,
}

/// `    iPhone 16 (5A0C…-…) (Booted)` lines, under `-- iOS 18.2 --` headers
/// (other systems' devices are left out).
fn parse_simulators(list: &str) -> Vec<Simulator> {
    let mut ios = false;
    let mut devices = Vec::new();
    for line in list.lines() {
        let line = line.trim();
        if let Some(header) = line.strip_prefix("-- ") {
            ios = header.starts_with("iOS ");
            continue;
        }
        if !ios {
            continue;
        }
        // `Name (ID) (State)`: the identifier is the last parenthesis but
        // one.
        let mut parts: Vec<&str> = line.rsplitn(3, " (").collect();
        if parts.len() != 3 {
            continue;
        }
        parts.reverse();
        let (name, id, state) = (parts[0], parts[1], parts[2]);
        devices.push(Simulator {
            name: name.to_owned(),
            id: id.trim_end_matches(')').to_owned(),
            booted: state.starts_with("Booted"),
        });
    }
    devices
}

/// The one device `devicectl` lists as available, else an error listing
/// what it found.
fn connected_device() -> Result<String, String> {
    let list = xcrun(&["devicectl", "list", "devices"])?;
    let found = parse_devices(&list);
    match found.as_slice() {
        [one] => Ok(one.clone()),
        [] => Err(format!(
            "no device is connected and paired; connect the phone, unlock it and trust this Mac\n{list}"
        )),
        _ => Err(format!(
            "more than one device is connected: set `device` under `[ios]`, or pass --device=<identifier>\n{list}"
        )),
    }
}

/// The identifiers of `devicectl list devices` rows that are available:
/// the UUID-shaped word on a line whose state says `available` or
/// `connected`.
fn parse_devices(list: &str) -> Vec<String> {
    list.lines()
        .filter(|line| line.contains("available") || line.contains("connected"))
        .filter(|line| !line.contains("unavailable"))
        .filter_map(|line| line.split_whitespace().find(|word| is_uuid(word)))
        .map(str::to_owned)
        .collect()
}

fn is_uuid(word: &str) -> bool {
    let groups: Vec<&str> = word.split('-').collect();
    groups.iter().map(|group| group.len()).eq([8, 4, 4, 4, 12])
        && groups
            .iter()
            .all(|group| group.chars().all(|c| c.is_ascii_hexdigit()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use lilac_manifest::Orientation;

    fn target(triple: &str) -> Target {
        Target::parse(triple).expect("triple")
    }

    fn sdk() -> Sdk {
        Sdk {
            path: PathBuf::from("/sdk/iPhoneOS18.2.sdk"),
            version: "18.2".to_owned(),
            build: Some("22C146".to_owned()),
            runtime: Some(PathBuf::from("/rt/libclang_rt.ios.a")),
        }
    }

    fn strings(args: &[OsString]) -> Vec<String> {
        args.iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn links_against_the_sdk() {
        let device = target("aarch64-apple-ios");
        let info = device.link_info().expect("links");
        let ios = Ios {
            frameworks: vec!["UIKit".to_owned(), "Metal".to_owned()],
            link_args: vec!["sdl/{sdk}/libSDL3.a".to_owned()],
            ..Ios::default()
        };
        let args = link_args(
            &info,
            device,
            &sdk(),
            &ios,
            &[PathBuf::from("game.o")],
            Path::new("Game.app/game"),
            &["-ObjC".to_owned()],
        );
        let line = strings(&args).join(" ");
        assert_eq!(
            line,
            "-flavor darwin game.o -arch arm64 -platform_version ios 15.0 18.2 \
             -syslibroot /sdk/iPhoneOS18.2.sdk -lSystem -lobjc -framework UIKit -framework Metal \
             -rpath @executable_path/Frameworks -dead_strip_dylibs -e _.lilac.native_entry \
             -o Game.app/game sdl/iphoneos/libSDL3.a -ObjC /rt/libclang_rt.ios.a"
        );
        let simulator = target("x86_64-apple-ios-simulator");
        let line = strings(&link_args(
            &info,
            simulator,
            &sdk(),
            &Ios::default(),
            &[PathBuf::from("o")],
            Path::new("e"),
            &[],
        ))
        .join(" ");
        assert!(
            line.contains("-arch x86_64 -platform_version ios-simulator 15.0 18.2"),
            "{line}"
        );
    }

    #[test]
    fn sdk_and_xcode_versions() {
        assert_eq!(version_in("iPhoneOS18.2.sdk").as_deref(), Some("18.2"));
        assert_eq!(
            version_in("iPhoneSimulator17.0.1.sdk").as_deref(),
            Some("17.0.1")
        );
        assert_eq!(version_in("iPhoneOS.sdk"), None);
        let xcode = parse_xcode("Xcode 16.2\nBuild version 16C5032a\n");
        assert_eq!(xcode.version.as_deref(), Some("1620"));
        assert_eq!(xcode.build.as_deref(), Some("16C5032a"));
        assert_eq!(parse_xcode("Xcode 9.4.1").version.as_deref(), Some("0941"));
    }

    #[test]
    fn info_plist_says_what_ios_needs() {
        let ios = Ios {
            bundle_id: Some("com.example.game".to_owned()),
            display_name: Some("My <Game>".to_owned()),
            orientations: vec![Orientation::Landscape, Orientation::PortraitUpsideDown],
            info: vec![
                (
                    "NSCameraUsageDescription".to_owned(),
                    InfoValue::Text("Scans & reads".to_owned()),
                ),
                ("UIFileSharingEnabled".to_owned(), InfoValue::Bool(true)),
                (
                    "UIBackgroundModes".to_owned(),
                    InfoValue::Texts(vec!["audio".to_owned()]),
                ),
            ],
            ..Ios::default()
        };
        let device = target("aarch64-apple-ios");
        let plist = info_plist(&PlistFacts {
            name: "game",
            bundle_id: "com.example.game",
            ios: &ios,
            target: &device,
            sdk: &sdk(),
            xcode: &Xcode {
                version: Some("1620".to_owned()),
                build: None,
            },
            icon: true,
        });
        for line in [
            "<plist version=\"1.0\">",
            "<key>CFBundleExecutable</key>\n<string>game</string>",
            "<key>CFBundleIdentifier</key>\n<string>com.example.game</string>",
            "<key>CFBundleDisplayName</key>\n<string>My &lt;Game&gt;</string>",
            "<key>CFBundleSupportedPlatforms</key>\n<array>\n<string>iPhoneOS</string>",
            "<key>DTSDKName</key>\n<string>iphoneos18.2</string>",
            "<key>DTXcode</key>\n<string>1620</string>",
            "<key>MinimumOSVersion</key>\n<string>15.0</string>",
            "<key>UIDeviceFamily</key>\n<array>\n<integer>1</integer>\n<integer>2</integer>",
            "<key>UILaunchScreen</key>\n<dict/>",
            "<key>CFBundleIconName</key>\n<string>AppIcon</string>",
            // iPhones never take upside down.
            "<key>UISupportedInterfaceOrientations</key>\n<array>\n\
             <string>UIInterfaceOrientationLandscapeLeft</string>\n\
             <string>UIInterfaceOrientationLandscapeRight</string>\n</array>",
            "<key>UISupportedInterfaceOrientations~ipad</key>\n<array>\n\
             <string>UIInterfaceOrientationLandscapeLeft</string>\n\
             <string>UIInterfaceOrientationLandscapeRight</string>\n\
             <string>UIInterfaceOrientationPortraitUpsideDown</string>\n</array>",
            "<key>NSCameraUsageDescription</key>\n<string>Scans &amp; reads</string>",
            "<key>UIFileSharingEnabled</key>\n<true/>",
            "<key>UIBackgroundModes</key>\n<array>\n<string>audio</string>\n</array>",
        ] {
            assert!(plist.contains(line), "{line}\n{plist}");
        }
        assert!(!plist.contains("DTXcodeBuild"), "{plist}");
        let simulator = target("aarch64-apple-ios-simulator");
        let plist = info_plist(&PlistFacts {
            name: "game",
            bundle_id: "a.b",
            ios: &Ios {
                devices: Devices::Iphone,
                ..Ios::default()
            },
            target: &simulator,
            sdk: &sdk(),
            xcode: &Xcode::default(),
            icon: false,
        });
        assert!(
            plist.contains("<string>iPhoneSimulator</string>"),
            "{plist}"
        );
        assert!(!plist.contains("~ipad"), "{plist}");
        assert!(!plist.contains("CFBundleIcons"), "{plist}");
    }

    /// The keys the build writes are the ones `ios.info` refuses.
    #[test]
    fn written_info_keys_are_listed() {
        let target = target("aarch64-apple-ios");
        let plist = info_plist(&PlistFacts {
            name: "game",
            bundle_id: "a.b",
            ios: &Ios::default(),
            target: &target,
            sdk: &sdk(),
            xcode: &parse_xcode("Xcode 16.2\nBuild version 16C5032a\n"),
            icon: true,
        });
        // The icons' dictionaries hold keys of their own.
        let nested = [
            "CFBundlePrimaryIcon",
            "CFBundleIconFiles",
            "CFBundleIconName",
        ];
        let mut written: Vec<&str> = plist
            .split("<key>")
            .skip(1)
            .filter_map(|rest| rest.split("</key>").next())
            .filter(|key| !nested.contains(key))
            .collect();
        written.sort_unstable();
        let listed: Vec<&str> = lilac_manifest::WRITTEN_INFO
            .iter()
            .map(|(key, _)| *key)
            .collect();
        assert_eq!(written, listed);
    }

    const PROFILE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0">
<dict>
	<key>AppIDName</key>
	<string>XC Wildcard</string>
	<key>ExpirationDate</key>
	<date>2027-03-01T10:00:00Z</date>
	<key>Entitlements</key>
	<dict>
		<key>application-identifier</key>
		<string>ABCDE12345.*</string>
		<key>keychain-access-groups</key>
		<array>
			<string>ABCDE12345.*</string>
		</array>
		<key>nested</key>
		<dict>
			<key>x</key>
			<true/>
		</dict>
		<key>get-task-allow</key>
		<true/>
	</dict>
	<key>Name</key>
	<string>iOS Team Provisioning Profile: *</string>
	<key>TeamIdentifier</key>
	<array>
		<string>ABCDE12345</string>
	</array>
</dict>
</plist>"#;

    fn profile(app_id: &str, expires: &str) -> Profile {
        Profile {
            path: PathBuf::from(format!("{app_id}.mobileprovision")),
            name: app_id.to_owned(),
            team: "ABCDE12345".to_owned(),
            app_id: format!("ABCDE12345.{app_id}"),
            expires: expires.to_owned(),
            entitlements: String::new(),
        }
    }

    #[test]
    fn profiles_read_and_match() {
        let read = Profile::parse(PathBuf::from("p"), PROFILE).expect("a profile");
        assert_eq!(read.team, "ABCDE12345");
        assert_eq!(read.app_id, "ABCDE12345.*");
        assert_eq!(read.name, "iOS Team Provisioning Profile: *");
        assert_eq!(read.expires, "2027-03-01T10:00:00Z");
        assert!(read.entitlements.starts_with("<dict>"));
        assert!(read.entitlements.ends_with("</dict>"));
        assert!(read.entitlements.contains("get-task-allow"));
        assert!(read
            .entitlements_plist()
            .contains("<plist version=\"1.0\">\n<dict>"));

        let now = "2026-12-11T00:00:00Z";
        let profiles = [
            profile("*", "2027-01-01T00:00:00Z"),
            profile("com.example.*", "2027-01-01T00:00:00Z"),
            profile("com.example.game", "2026-01-01T00:00:00Z"),
            profile("com.other.game", "2028-01-01T00:00:00Z"),
        ];
        // The exact one has expired, so the narrowest wildcard wins.
        let chosen = choose_profile(&profiles, None, "com.example.game", now).expect("one");
        assert_eq!(chosen.name, "com.example.*");
        let chosen = choose_profile(&profiles, Some("ABCDE12345"), "com.other.game", now);
        assert_eq!(chosen.map(|p| p.name.as_str()), Some("com.other.game"));
        assert!(choose_profile(&profiles, Some("ZZZZZ99999"), "com.example.game", now).is_none());
        let chosen = choose_profile(&profiles, None, "org.thing", now).expect("wildcard");
        assert_eq!(chosen.name, "*");
    }

    #[test]
    fn dates_are_iso() {
        assert_eq!(iso_time(0), "1970-01-01T00:00:00Z");
        assert_eq!(iso_time(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(iso_time(1_796_947_199), "2026-12-10T23:59:59Z");
    }

    #[test]
    fn simulators_and_devices_parse() {
        let list = "== Devices ==\n\
            -- iOS 18.2 --\n    \
            iPhone 16 Pro (5A0C8C3E-1111-2222-3333-444455556666) (Shutdown)\n    \
            iPad (A10) (6B1D9D4F-1111-2222-3333-444455556666) (Booted)\n\
            -- watchOS 11.2 --\n    \
            Apple Watch (7C2E0E50-1111-2222-3333-444455556666) (Shutdown)\n";
        assert_eq!(
            parse_simulators(list),
            [
                Simulator {
                    name: "iPhone 16 Pro".to_owned(),
                    id: "5A0C8C3E-1111-2222-3333-444455556666".to_owned(),
                    booted: false,
                },
                Simulator {
                    name: "iPad (A10)".to_owned(),
                    id: "6B1D9D4F-1111-2222-3333-444455556666".to_owned(),
                    booted: true,
                },
            ]
        );
        let devices = "Devices:\n\
            Name     Hostname                    Identifier                             State                Model\n\
            ------   -------------------------   ------------------------------------   ------------------   ------\n\
            Phone    Phone.coredevice.local      0A1B2C3D-0000-1111-2222-333344445555   available (paired)   iPhone 15\n\
            Old      Old.coredevice.local        9A1B2C3D-0000-1111-2222-333344445555   unavailable          iPhone X\n";
        assert_eq!(
            parse_devices(devices),
            ["0A1B2C3D-0000-1111-2222-333344445555"]
        );
    }
}
