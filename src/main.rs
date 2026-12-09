use crate::config::{LogTarget, get_config};
use crate::outputs::{BarVisibility, Outputs};
use crate::theme::BarLayout;
use app::App;
use clap::Parser;
use flexi_logger::{
    Age, Cleanup, Criterion, FileSpec, LogSpecBuilder, LogSpecification, Logger, Naming,
};
use iced::{
    Font, KeyboardInteractivity, Layer, LayerShellSettings,
    font::{Stretch as FontStretch, Style as FontStyle, Weight as FontWeight},
};
use log::{debug, error, info, warn};
use std::backtrace::Backtrace;
use std::panic;
use std::path::{Path, PathBuf};

mod app;
mod components;
mod config;
mod i18n;
mod ipc;
mod modules;
mod osd;
mod outputs;
mod services;
mod theme;
mod utils;
mod xdg;

const NERD_FONT: &[u8] = include_bytes!("../target/generated/SymbolsNerdFont-Regular-Subset.ttf");
const NERD_FONT_MONO: &[u8] =
    include_bytes!("../target/generated/SymbolsNerdFontMono-Regular-Subset.ttf");
const CUSTOM_FONT: &[u8] = include_bytes!("../assets/AshellCustomIcon-Regular.otf");
const HEIGHT: f64 = 26.;
const TMP_FILE_SIZE: u64 = 10 * 1024 * 1024;
const VERSION: &str = concat!(env!("CARGO_PKG_VERSION"), " (", env!("GIT_HASH"), ")");

#[derive(Parser, Debug)]
#[command(version = VERSION, about = env!("CARGO_PKG_DESCRIPTION"))]
struct Args {
    #[arg(short, long, value_parser = clap::value_parser!(PathBuf))]
    config_path: Option<PathBuf>,

    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(clap::Subcommand, Debug)]
enum Command {
    /// Send a message to a running ashell instance
    Msg {
        #[command(subcommand)]
        command: ipc::IpcCommand,
    },
}

fn get_log_spec(log_level: &str) -> LogSpecification {
    let new_spec = LogSpecification::env_or_parse(log_level);

    match new_spec {
        Ok(spec) => spec,
        Err(err) => {
            warn!("Failed to parse log level: {err}, use the default");

            LogSpecification::default()
        }
    }
}

fn fontdb_weight_to_iced(weight: fontdb::Weight) -> FontWeight {
    // Map fontdb::Weight to iced::font::Weight.
    // fontdb uses numeric values (100..=1000); iced uses named variants.
    let numeric_weight = weight.0;
    if numeric_weight <= 150 {
        FontWeight::Thin
    } else if numeric_weight <= 250 {
        FontWeight::ExtraLight
    } else if numeric_weight <= 350 {
        FontWeight::Light
    } else if numeric_weight <= 450 {
        FontWeight::Normal
    } else if numeric_weight <= 550 {
        FontWeight::Medium
    } else if numeric_weight <= 650 {
        FontWeight::Semibold
    } else if numeric_weight <= 750 {
        FontWeight::Bold
    } else if numeric_weight <= 850 {
        FontWeight::ExtraBold
    } else {
        FontWeight::Black
    }
}

fn fontdb_stretch_to_iced(stretch: fontdb::Stretch) -> FontStretch {
    match stretch {
        fontdb::Stretch::UltraCondensed => FontStretch::UltraCondensed,
        fontdb::Stretch::ExtraCondensed => FontStretch::ExtraCondensed,
        fontdb::Stretch::Condensed => FontStretch::Condensed,
        fontdb::Stretch::SemiCondensed => FontStretch::SemiCondensed,
        fontdb::Stretch::Normal => FontStretch::Normal,
        fontdb::Stretch::SemiExpanded => FontStretch::SemiExpanded,
        fontdb::Stretch::Expanded => FontStretch::Expanded,
        fontdb::Stretch::ExtraExpanded => FontStretch::ExtraExpanded,
        fontdb::Stretch::UltraExpanded => FontStretch::UltraExpanded,
    }
}

/// Files of every face of `family`, deduplicated.
///
/// `None` means fontconfig itself is unavailable, the only case where callers
/// should fall back to scanning everything.
fn family_files(family: &str) -> Option<Vec<String>> {
    let output = std::process::Command::new("fc-list")
        .arg("--format")
        .arg("%{file}\n")
        .arg(format!(":family={family}"))
        .output()
        .ok()?;

    if !output.status.success() {
        return None;
    }

    // A .ttc or a family listed per face repeats the same path; keep one.
    let mut seen = std::collections::HashSet::new();
    let files = String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .filter(|path| seen.insert((*path).to_string()))
        .map(str::to_string)
        .collect();

    Some(files)
}

/// Load only the faces of `family` into `db`.
///
/// `Database::load_system_fonts()` walks every font directory and reads each
/// file in full to index it. On a machine with a large Nerd Font pack that is
/// several GB of I/O before the first frame (9 GB here), so instead ask
/// fontconfig for just this family's files.
///
/// Returns `false` when fontconfig is unavailable, which is the only case where
/// the caller should fall back to a full scan. An unknown family returns `true`
/// with an empty database on purpose: falling back there would make a typo in
/// `font_name` pay the very cost this function exists to avoid.
fn load_family_fonts(db: &mut fontdb::Database, family: &str) -> bool {
    let Some(files) = family_files(family) else {
        return false;
    };

    for path in files {
        db.load_font_file(path).ok();
    }

    true
}

/// The first file fontconfig picks for `pattern`.
fn match_file(pattern: &str) -> Option<String> {
    let output = std::process::Command::new("fc-match")
        .args(["--format", "%{file}", pattern])
        .output()
        .ok()?;

    if !output.status.success() {
        return None;
    }

    let file = String::from_utf8_lossy(&output.stdout).trim().to_string();
    (!file.is_empty()).then_some(file)
}

/// Directories needed to render `font_name` plus the usual fallback families.
///
/// This is what ashell uses when `font_dirs` is empty. It keeps text, emoji,
/// symbol and CJK fallback working while leaving unrelated font packs (Nerd
/// Fonts, theme fonts) out of the startup scan.
fn derived_font_dirs(font_name: Option<&str>) -> Vec<String> {
    let mut dirs = std::collections::BTreeSet::new();
    let mut add = |file: &str| {
        if let Some(parent) = Path::new(file).parent() {
            dirs.insert(parent.display().to_string());
        }
    };

    if let Some(name) = font_name {
        for file in family_files(name).unwrap_or_default() {
            add(&file);
        }
    }

    for pattern in [
        "sans-serif",
        "serif",
        "monospace",
        "Noto Color Emoji",
        "Symbols Nerd Font Mono",
        "sans-serif:lang=zh-cn",
        "sans-serif:lang=ja",
    ] {
        if let Some(file) = match_file(pattern) {
            add(&file);
        }
    }

    dirs.into_iter().collect()
}

/// Escape a value for the generated fontconfig file.
fn xml_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// Expand a leading `~/` without pulling in an extra dependency.
fn expand_dir(dir: &str) -> String {
    match (dir.strip_prefix("~/"), std::env::var("HOME")) {
        (Some(rest), Ok(home)) => format!("{home}/{rest}"),
        _ => dir.to_string(),
    }
}

/// Resolve a fontconfig generic family to a concrete one.
fn generic_family(pattern: &str) -> Option<String> {
    let output = std::process::Command::new("fc-match")
        .args(["--format", "%{family[0]}", pattern])
        .output()
        .ok()?;

    if !output.status.success() {
        return None;
    }

    let family = String::from_utf8_lossy(&output.stdout).trim().to_string();
    (!family.is_empty()).then_some(family)
}

/// Restrict font discovery to `dirs` for the whole process.
///
/// iced builds its font database from the fontconfig configuration, so pointing
/// `FONTCONFIG_FILE` at a generated file that lists only `dirs` keeps startup
/// proportional to the fonts actually in use. Generic families are resolved
/// before the override, otherwise `sans-serif`/`serif`/`monospace` would lose
/// their meaning for glyph fallback.
///
/// Must run before the iced application starts: cosmic-text reads the variable
/// once, when it builds the font system.
fn restrict_font_dirs(dirs: &[String]) -> anyhow::Result<PathBuf> {
    use std::fmt::Write as _;

    let mut xml = String::from(
        "<?xml version=\"1.0\"?>\n<!DOCTYPE fontconfig SYSTEM \"fonts.dtd\">\n<fontconfig>\n",
    );

    for dir in dirs {
        let _ = writeln!(xml, "  <dir>{}</dir>", xml_escape(&expand_dir(dir)));
    }

    for generic in ["sans-serif", "serif", "monospace"] {
        if let Some(family) = generic_family(generic) {
            let _ = writeln!(
                xml,
                "  <alias><family>{generic}</family>\
                 <prefer><family>{}</family></prefer></alias>",
                xml_escape(&family)
            );
        }
    }

    xml.push_str("</fontconfig>\n");

    let path = xdg::get_runtime_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("ashell-fonts.conf");
    std::fs::write(&path, xml)?;

    // SAFETY: called from main() before the iced runtime and its worker
    // threads exist, so no other thread can be reading the environment.
    unsafe { std::env::set_var("FONTCONFIG_FILE", &path) };

    Ok(path)
}

// NOTE: workaround for iced-rs/iced#2847 — iced 0.14 doesn't expose face
// selection, so cosmic-text's matcher can silently jump to another family
// when the requested weight/stretch/style has no exact face. We pre-resolve
// the real face here and pass its actual attributes so the matcher stays put.
// Remove once iced exposes face selection. Builds a small font DB containing
// only the requested family (see `load_family_fonts`), so the cost stays
// proportional to that font rather than to every font installed.
fn resolve_font(name: &str, requested_weight: u16) -> Font {
    let mut db = fontdb::Database::new();
    if !load_family_fonts(&mut db, name) {
        db.load_system_fonts();
    }

    // Find the best matching face for the requested weight with Normal
    // style/stretch. cosmic-text's font matcher re-scores all faces and
    // prefers a face whose weight/stretch/style are closest to the requested
    // ones. So if the user asks for `Weight::Normal` (400) but the font only
    // has a face with weight=500 (Medium), the matcher will prefer a different
    // font with weight=400 — a silent fallback. To work around this, we detect
    // the closest available face in the requested family and pass its actual
    // weight to iced so the matcher's scoring keeps us on the right font.
    let best_face = db
        .faces()
        .filter(|f| f.families.iter().any(|(fam, _)| fam == name))
        .min_by_key(|f| {
            // Score: prefer Normal style/stretch, then closest weight.
            let style_penalty = if f.style == fontdb::Style::Normal {
                0
            } else {
                100
            };
            let stretch_penalty = if f.stretch == fontdb::Stretch::Normal {
                0
            } else {
                100
            };
            let weight_penalty = f.weight.0.abs_diff(requested_weight) / 10;
            style_penalty + stretch_penalty + weight_penalty
        });

    let Some(face) = best_face else {
        warn!("Font '{}' was not found in the system font database.", name);
        warn!("  Use `fc-list` to list all available fonts and their exact family names.");
        // fontdb indexes only the typographic family, so the per-weight names
        // `fc-list` also prints (e.g. "Open Sans Light") never match here.
        warn!(
            "  Use the family shared by all weights (e.g. \"Open Sans\", not \"Open Sans Light\") \
             and pick the weight with `font_weight`."
        );
        return Font::with_name(Box::leak(name.to_string().into_boxed_str()));
    };

    let weight = face.weight;
    let iced_weight = fontdb_weight_to_iced(weight);

    if weight.0 != requested_weight {
        warn!(
            "Font '{name}' has no face with weight={requested_weight} style=Normal. \
             Using the closest available face (weight={}, style={:?}). \
             Note: text rendered in a different weight (e.g. Bold) may look \
             the same as regular text, since this font has no separate faces \
             for those weights. Run `fc-list | grep -i {short_name}` to see \
             all available faces of this font.",
            weight.0,
            face.style,
            short_name = name.split_whitespace().next().unwrap_or(name),
        );
    }

    Font {
        family: iced::font::Family::Name(Box::leak(name.to_string().into_boxed_str())),
        weight: iced_weight,
        stretch: fontdb_stretch_to_iced(face.stretch),
        style: match face.style {
            fontdb::Style::Italic | fontdb::Style::Oblique => FontStyle::Italic,
            fontdb::Style::Normal => FontStyle::Normal,
        },
    }
}

fn main() -> iced::Result {
    let args = Args::parse();

    if let Some(Command::Msg { command }) = &args.command {
        if let Err(e) = ipc::run_client(command) {
            eprintln!("Error: {e:#}");
            std::process::exit(1);
        }
        std::process::exit(0);
    }

    debug!("args: {args:?}");

    let log_prefs = config::read_logging_config(args.config_path.as_ref());

    let log_spec = LogSpecBuilder::new()
        .default(log::LevelFilter::Info)
        .build();
    let log_directory = match log_prefs.target {
        LogTarget::File => log_prefs
            .log_directory()
            .inspect_err(|e| {
                eprintln!("ashell: cannot use a log directory: {e:#}, logging to stderr")
            })
            .ok(),
        LogTarget::Stdout | LogTarget::Stderr => None,
    };
    let logger = match &log_directory {
        Some(directory) => {
            let logger = Logger::with(log_spec)
                .log_to_file(FileSpec::default().directory(directory))
                .rotate(
                    Criterion::AgeOrSize(Age::Day, TMP_FILE_SIZE),
                    Naming::Timestamps,
                    Cleanup::KeepLogFiles(7),
                );
            if cfg!(debug_assertions) {
                logger.duplicate_to_stdout(flexi_logger::Duplicate::All)
            } else {
                logger
            }
        }
        None if matches!(log_prefs.target, LogTarget::Stdout) => {
            Logger::with(log_spec).log_to_stdout()
        }
        None => Logger::with(log_spec).log_to_stderr(),
    };
    let logger = logger.start().unwrap_or_else(|e| {
        eprintln!("Failed to initialize logger: {e}, falling back to stderr-only");
        Logger::with(
            LogSpecBuilder::new()
                .default(log::LevelFilter::Info)
                .build(),
        )
        .start()
        .expect("critical: cannot initialize any logger")
    });
    panic::set_hook(Box::new(|info| {
        let b = Backtrace::capture();
        error!("Panic: {info} \n {b}");
    }));

    info!("ashell {VERSION}");

    if xdg::get_runtime_dir().is_none() {
        warn!(
            "XDG_RUNTIME_DIR is unset or invalid, ashell's runtime files fall back to {}",
            xdg::fallback_dir().display()
        );
    }

    let (config, config_path) = get_config(args.config_path.as_ref()).unwrap_or_else(|err| {
        error!("Failed to read config: {err}");

        std::process::exit(1);
    });

    logger.set_new_spec(get_log_spec(&config.logging.level));

    // An explicit list wins; otherwise derive the smallest set that still
    // covers text, emoji and CJK fallback, so `font_dirs` is not needed to get
    // a fast startup.
    let font_dirs = if config.appearance.font_dirs.is_empty() {
        derived_font_dirs(config.appearance.font_name.as_deref())
    } else {
        config.appearance.font_dirs.clone()
    };

    if !font_dirs.is_empty() {
        match restrict_font_dirs(&font_dirs) {
            Ok(path) => info!(
                "font discovery restricted to {} ({})",
                font_dirs.join(", "),
                path.display()
            ),
            Err(err) => warn!("Could not restrict font directories: {err:#}"),
        }
    }

    let font = if let Some(font_name) = &config.appearance.font_name {
        resolve_font(font_name, config.appearance.font_weight.value())
    } else {
        // The default family is cosmic-text's own pick, so a weight it has no
        // exact face for would silently switch to another family.
        if config.appearance.font_weight != config::FontWeight::Normal {
            warn!("`font_weight` is ignored because `font_name` is not set.");
        }
        Font::DEFAULT
    };

    let geometry = Outputs::bar_geometry(
        BarLayout::from_appearance(&config.appearance.bar),
        config.position,
        config.appearance.scale_factor,
        BarVisibility::Shown,
    );

    let iced_layer = match config.layer {
        config::Layer::Top => Layer::Top,
        config::Layer::Bottom => Layer::Bottom,
        config::Layer::Overlay => Layer::Overlay,
    };

    iced::application(
        App::new((logger, config.clone(), config_path)),
        App::update,
        App::view,
    )
    .layer_shell(LayerShellSettings {
        anchor: geometry.anchor,
        layer: iced_layer,
        exclusive_zone: geometry.exclusive_zone,
        margin: geometry.margin,
        size: Some(geometry.size),
        keyboard_interactivity: KeyboardInteractivity::None,
        namespace: "ashell-main-layer".into(),
        ..Default::default()
    })
    .subscription(App::subscription)
    .theme(App::theme)
    .scale_factor(App::scale_factor)
    .font(NERD_FONT)
    .font(NERD_FONT_MONO)
    .font(CUSTOM_FONT)
    .default_font(font)
    .run()
}
