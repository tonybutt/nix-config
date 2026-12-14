use std::env;
use std::io;
use std::path::PathBuf;

use anyhow::Context;
use clap::{ArgGroup, CommandFactory, Parser, Subcommand};
use clap_complete::Shell;
use obs_music_overlay::art::{ArtProxy, SPOTIFY_IMAGES};
use obs_music_overlay::ble;
use obs_music_overlay::jam::{JamLink, JamStore};
use obs_music_overlay::listen;
use obs_music_overlay::steps::{self, StepsHandle};
use obs_music_overlay::stock;
use obs_music_overlay::tempo::BpmRange;
use obs_music_overlay::{server, state};
use tracing_subscriber::EnvFilter;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

const BIN_NAME: &str = "obsctl";

#[derive(Debug, Parser)]
#[command(name = BIN_NAME, about = "OBS music overlay server")]
struct Args {
    #[arg(long, default_value_t = 7317)]
    port: u16,
    #[arg(long)]
    html: Option<PathBuf>,
    #[arg(long)]
    jam_html: Option<PathBuf>,
    #[arg(long)]
    heart_html: Option<PathBuf>,
    #[arg(long)]
    brand_html: Option<PathBuf>,
    #[arg(long)]
    stock_html: Option<PathBuf>,
    /// Ticker symbol shown on the stock card; repeat for more rows
    #[arg(long = "stock-symbol", default_value = "NVDA", value_parser = stock::parse_symbol)]
    stock_symbols: Vec<String>,
    #[arg(long)]
    steps_html: Option<PathBuf>,
    /// Garmin helper program that prints today's step count; omit to disable
    #[arg(long)]
    garmin_steps: Option<String>,
    /// Tempo range (BPM) in which catJAM dances, as MIN-MAX
    #[arg(long, default_value = "110-130")]
    catjam_bpm: BpmRange,
    #[arg(long, hide = true, default_value = "pw-record")]
    pw_record: String,
    /// Bluetooth address of the heart rate monitor (default: first found)
    #[arg(long)]
    heart_device: Option<String>,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Set or clear the Spotify Jam link shown on the Jam card
    #[command(group(ArgGroup::new("action").required(true).args(["url", "clear"])))]
    Jam {
        /// Jam link from Spotify (a spotify.link or open.spotify.com URL)
        url: Option<String>,
        /// Remove the stored link
        #[arg(long)]
        clear: bool,
    },
    /// Print a shell completion script
    #[command(hide = true)]
    Completions {
        /// Shell to generate for
        shell: Shell,
    },
}

fn init_tracing() -> anyhow::Result<()> {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let registry = tracing_subscriber::registry().with(filter);
    if env::var_os("JOURNAL_STREAM").is_some() {
        let journald = tracing_journald::layer()
            .context("opening the journald socket")?
            .with_field_prefix(None);
        registry.with(journald).init();
    } else {
        registry.with(tracing_forest::ForestLayer::default()).init();
    }
    Ok(())
}

fn share_file(name: &str) -> anyhow::Result<PathBuf> {
    let exe = env::current_exe().context("locating the current executable")?;
    let prefix = exe
        .parent()
        .and_then(|bin| bin.parent())
        .context("finding the install prefix of the executable")?;
    Ok(prefix.join("share/obs-music-overlay").join(name))
}

fn jam_store() -> anyhow::Result<JamStore> {
    let path = JamStore::default_path().context("locating the jam link file")?;
    Ok(JamStore::new(path))
}

fn run_jam(url: Option<&str>) -> anyhow::Result<()> {
    let store = jam_store()?;
    if let Some(url) = url {
        let link = JamLink::parse(url).context("invalid jam link")?;
        store.save(&link).context("storing the jam link")?;
        println!("jam link set (version {})", link.version());
    } else {
        store.clear().context("removing the jam link")?;
        println!("jam link cleared");
    }
    Ok(())
}

fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    match &args.command {
        Some(Command::Jam { url, .. }) => return run_jam(url.as_deref()),
        Some(Command::Completions { shell }) => {
            clap_complete::generate(*shell, &mut Args::command(), BIN_NAME, &mut io::stdout());
            return Ok(());
        }
        None => {}
    }
    init_tracing()?;
    let html = match args.html {
        Some(path) => path,
        None => share_file("index.html")?,
    };
    let jam_html = match args.jam_html {
        Some(path) => path,
        None => share_file("jam.html")?,
    };
    let heart_html = match args.heart_html {
        Some(path) => path,
        None => share_file("heart.html")?,
    };
    let brand_html = match args.brand_html {
        Some(path) => path,
        None => share_file("brand.html")?,
    };
    let stock_html = match args.stock_html {
        Some(path) => path,
        None => share_file("stock.html")?,
    };
    let steps_html = match args.steps_html {
        Some(path) => path,
        None => share_file("steps.html")?,
    };
    stock::unique_symbols(&args.stock_symbols).map_err(|e| anyhow::anyhow!(e))?;
    let mut app = server::App {
        art: ArtProxy::new(SPOTIFY_IMAGES.to_owned()),
        jam: jam_store()?,
        jam_html,
        heart_html,
        brand_html,
        stock_html,
        steps_html,
        tempo: listen::spawn(&args.pw_record),
        catjam_bpm: args.catjam_bpm,
        heart: ble::spawn(args.heart_device.clone()),
        stocks: stock::Stocks::spawn(&args.stock_symbols, stock::YAHOO),
        steps: match args.garmin_steps.clone() {
            Some(program) => steps::spawn(program),
            None => StepsHandle::fixed(None),
        },
    };
    let server = server::bind(args.port).context("starting the overlay server")?;
    tracing::info!(port = args.port, html = %html.display(), "serving overlay");
    server::serve(&server, state::read_state, &html, &mut app);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults() {
        let args = Args::try_parse_from(["obsctl"]).unwrap();
        assert_eq!(args.port, 7317);
        assert_eq!(args.html, None);
        assert_eq!(args.jam_html, None);
        assert!(args.command.is_none());
    }

    #[test]
    fn catjam_bpm_flag() {
        let a = Args::try_parse_from(["obsctl"]).unwrap();
        assert_eq!(a.catjam_bpm, BpmRange::DEFAULT);
        let a = Args::try_parse_from(["obsctl", "--catjam-bpm", "100-110"]).unwrap();
        assert_eq!((a.catjam_bpm.min, a.catjam_bpm.max), (100.0, 110.0));
        assert_eq!(a.pw_record, "pw-record");
    }

    #[test]
    fn heart_device_flag() {
        assert_eq!(Args::try_parse_from(["obsctl"]).unwrap().heart_device, None);
        let a = Args::try_parse_from(["obsctl", "--heart-device", "90:F1:57:1B:4A:2C"]).unwrap();
        assert_eq!(a.heart_device.as_deref(), Some("90:F1:57:1B:4A:2C"));
    }

    #[test]
    fn bad_range_flag() {
        assert!(Args::try_parse_from(["obsctl", "--catjam-bpm", "130-110"]).is_err());
    }

    #[test]
    fn port_flag() {
        let args = Args::try_parse_from(["obsctl", "--port", "7318"]).unwrap();
        assert_eq!(args.port, 7318);
    }

    #[test]
    fn html_flag() {
        let args = Args::try_parse_from(["obsctl", "--html", "/x/y.html"]).unwrap();
        assert_eq!(args.html, Some(PathBuf::from("/x/y.html")));
    }

    #[test]
    fn stock_flags() {
        let a = Args::try_parse_from(["obsctl"]).unwrap();
        assert_eq!(a.stock_symbols, ["NVDA"]);
        let a = Args::try_parse_from([
            "obsctl",
            "--stock-symbol",
            "NVDA",
            "--stock-symbol",
            "VERI",
            "--stock-html",
            "/s.html",
        ])
        .unwrap();
        assert_eq!(a.stock_symbols, ["NVDA", "VERI"]);
        assert_eq!(a.stock_html, Some(PathBuf::from("/s.html")));
        assert!(Args::try_parse_from(["obsctl", "--stock-symbol", "NV/DA"]).is_err());
    }

    #[test]
    fn steps_flags() {
        let a = Args::try_parse_from(["obsctl"]).unwrap();
        assert_eq!(a.garmin_steps, None);
        let a = Args::try_parse_from([
            "obsctl",
            "--garmin-steps",
            "/bin/gs",
            "--steps-html",
            "/s.html",
        ])
        .unwrap();
        assert_eq!(
            (a.garmin_steps.as_deref(), a.steps_html),
            (Some("/bin/gs"), Some(PathBuf::from("/s.html")))
        );
    }

    #[test]
    fn heart_html_flag() {
        let args = Args::try_parse_from(["obsctl", "--heart-html", "/h.html"]).unwrap();
        assert_eq!(args.heart_html, Some(PathBuf::from("/h.html")));
    }

    #[test]
    fn brand_html_flag() {
        assert_eq!(Args::try_parse_from(["obsctl"]).unwrap().brand_html, None);
        let args = Args::try_parse_from(["obsctl", "--brand-html", "/b.html"]).unwrap();
        assert_eq!(args.brand_html, Some(PathBuf::from("/b.html")));
    }

    #[test]
    fn jam_html_flag() {
        let args = Args::try_parse_from(["obsctl", "--jam-html", "/j.html"]).unwrap();
        assert_eq!(args.jam_html, Some(PathBuf::from("/j.html")));
    }

    #[test]
    fn jam_url() {
        let args = Args::try_parse_from(["obsctl", "jam", "https://spotify.link/x"]).unwrap();
        assert!(matches!(
            args.command,
            Some(Command::Jam {
                url: Some(_),
                clear: false
            })
        ));
    }

    #[test]
    fn jam_clear() {
        let args = Args::try_parse_from(["obsctl", "jam", "--clear"]).unwrap();
        assert!(matches!(
            args.command,
            Some(Command::Jam {
                url: None,
                clear: true
            })
        ));
    }

    #[test]
    fn completions_parse_and_generate() {
        let args = Args::try_parse_from(["obsctl", "completions", "zsh"]).unwrap();
        assert!(matches!(
            args.command,
            Some(Command::Completions { shell: Shell::Zsh })
        ));
        let mut out = Vec::new();
        clap_complete::generate(Shell::Zsh, &mut Args::command(), BIN_NAME, &mut out);
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("jam") && text.contains("--clear"));
    }

    #[test]
    fn jam_needs_exactly_one() {
        assert!(Args::try_parse_from(["obsctl", "jam"]).is_err());
        assert!(Args::try_parse_from(["obsctl", "jam", "u", "--clear"]).is_err());
    }
}
