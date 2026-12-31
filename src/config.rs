//! Small key=value settings file in %APPDATA%\Kagami.

use std::{fs, path::PathBuf};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Quality {
    Sharp,
    Balanced,
    Light,
}

impl Quality {
    /// (longest side in pixels, video bits per second)
    pub fn params(self) -> (u32, u32) {
        match self {
            Quality::Sharp => (1920, 12_000_000),
            Quality::Balanced => (1600, 8_000_000),
            Quality::Light => (1024, 3_000_000),
        }
    }
    fn name(self) -> &'static str {
        match self {
            Quality::Sharp => "sharp",
            Quality::Balanced => "balanced",
            Quality::Light => "light",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    pub quality: Quality,
    pub audio: bool,
    pub screen_off: bool,
    pub topmost: bool,
    /// Length of the phone's long side on screen, in 96-dpi units. 0 = choose automatically.
    pub size: u32,
    pub pos: Option<(i32, i32)>,
    /// Last known video size, so the window opens in the right shape.
    pub aspect: (u32, u32),
    pub last_serial: String,
    /// ip:port of a phone previously used over Wi-Fi.
    pub wifi: String,
    /// Serial number of that phone. In another network, something else may answer at its address.
    pub wifi_id: String,
    /// A phone was paired by QR code. adb finds those by searching the local network.
    pub paired: bool,
    /// Look for new versions of the app.
    pub updates: bool,
    /// Show the phone's notifications on the PC.
    pub notices: bool,
    /// How careful to be with the video encoder of the last phone; see session::Options.
    pub careful: u8,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            quality: Quality::Balanced,
            audio: true,
            screen_off: false,
            topmost: false,
            size: 0,
            pos: None,
            aspect: (1080, 2424),
            last_serial: String::new(),
            wifi: String::new(),
            wifi_id: String::new(),
            paired: false,
            updates: true,
            notices: true,
            careful: 0,
        }
    }
}

pub fn dir() -> PathBuf {
    if let Some(d) = std::env::var_os("KAGAMI_DATA") {
        return d.into();
    }
    PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join("Kagami")
}

impl Config {
    pub fn load() -> Config {
        Self::parse(&fs::read_to_string(dir().join("settings.ini")).unwrap_or_default())
    }

    pub fn save(&self) {
        // Written beside the old file first, so that a crash or power cut can't leave an empty one.
        let (file, new) = (dir().join("settings.ini"), dir().join("settings.ini.new"));
        let _ = fs::create_dir_all(dir());
        if let Err(e) = fs::write(&new, self.to_text()).and_then(|_| fs::rename(&new, &file)) {
            crate::log!("saving the settings: {e}");
        }
    }

    fn parse(text: &str) -> Config {
        let mut c = Config::default();
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            let (k, v) = (k.trim(), v.trim());
            match k {
                "quality" => {
                    c.quality = match v {
                        "sharp" => Quality::Sharp,
                        "light" => Quality::Light,
                        _ => Quality::Balanced,
                    }
                }
                "audio" => c.audio = v != "0",
                "screen_off" => c.screen_off = v == "1",
                "topmost" => c.topmost = v == "1",
                "size" => c.size = v.parse().unwrap_or(0).min(20_000),
                "pos" => c.pos = pair::<i32>(v).filter(|p| p.0.abs().max(p.1.abs()) < 100_000),
                "aspect" => {
                    if let Some((w, h)) = pair::<u32>(v).filter(|p| (16..=8192).contains(&p.0) && (16..=8192).contains(&p.1)) {
                        c.aspect = (w, h)
                    }
                }
                "last_serial" => c.last_serial = v.into(),
                "wifi" => c.wifi = v.into(),
                "wifi_id" => c.wifi_id = v.into(),
                "paired" => c.paired = v == "1",
                "updates" => c.updates = v != "0",
                "notices" => c.notices = v != "0",
                "careful" => c.careful = v.parse().unwrap_or(0).min(2),
                _ => {}
            }
        }
        c
    }

    fn to_text(&self) -> String {
        let mut s = format!(
            "quality={}\naudio={}\nscreen_off={}\ntopmost={}\nsize={}\naspect={},{}\nlast_serial={}\nwifi={}\nwifi_id={}\npaired={}\nupdates={}\nnotices={}\ncareful={}\n",
            self.quality.name(),
            self.audio as u8,
            self.screen_off as u8,
            self.topmost as u8,
            self.size,
            self.aspect.0,
            self.aspect.1,
            self.last_serial,
            self.wifi,
            self.wifi_id,
            self.paired as u8,
            self.updates as u8,
            self.notices as u8,
            self.careful
        );
        if let Some((x, y)) = self.pos {
            s += &format!("pos={x},{y}\n");
        }
        s
    }
}

fn pair<T: std::str::FromStr>(v: &str) -> Option<(T, T)> {
    let (a, b) = v.split_once(',')?;
    Some((a.trim().parse().ok()?, b.trim().parse().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let c = Config {
            quality: Quality::Light,
            audio: false,
            screen_off: true,
            topmost: true,
            size: 812,
            pos: Some((-40, 12)),
            aspect: (720, 1600),
            last_serial: "ABC".into(),
            wifi: "192.168.1.7:5555".into(),
            wifi_id: "4A1X".into(),
            paired: true,
            updates: false,
            notices: false,
            careful: 1,
        };
        assert_eq!(Config::parse(&c.to_text()), c);
    }

    #[test]
    fn bad_values_fall_back() {
        assert_eq!(Config::parse("aspect=0,0\nsize=x\npos=1\nnonsense\n"), Config::default());
        assert_eq!(Config::parse("aspect=1,4000000000\nsize=-5\npos=2147483647,0\ncareful=200\n").aspect, (1080, 2424));
        let c = Config::parse("size=4000000000\npos=-1920,2147483647\n");
        assert_eq!((c.size, c.pos), (20_000, None));
    }
}
