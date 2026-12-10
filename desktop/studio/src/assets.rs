//! Recursos embebidos: los iconos propios de StreamHive (`assets/icons/*.svg`) y, de respaldo, los de
//! `gpui-component` (ojo, estrella, papelera…).
use gpui::{AssetSource, Result, SharedString};
use gpui_component::IconNamed;
use std::borrow::Cow;

macro_rules! icons {
    ($($variant:ident => $file:literal),* $(,)?) => {
        /// Iconos propios (se usan con `Icon::new(Ic::Mic)`).
        #[derive(Clone, Copy, Debug)]
        pub enum Ic { $($variant),* }
        impl IconNamed for Ic {
            fn path(self) -> SharedString {
                match self { $(Ic::$variant => concat!("icons/", $file, ".svg").into()),* }
            }
        }
        const OWN: &[(&str, &[u8])] = &[
            $((concat!("icons/", $file, ".svg"), include_bytes!(concat!("../assets/icons/", $file, ".svg")))),*
        ];
    };
}

icons! {
    Mic => "mic", MicOff => "mic-off", Video => "video", VideoOff => "video-off", Monitor => "monitor",
    Radio => "radio", Rec => "rec", Link => "link", Message => "message", Layers => "layers", Tv => "tv",
    Drive => "drive", Users => "users", Play => "play", Pause => "pause", Stop => "stop", Volume => "volume",
    VolumeOff => "volume-off", Image => "image", Film => "film", Grip => "grip", Columns => "columns",
    Swap => "arrow-right-left",
}

/// Logos de plataformas (Simple Icons, dominio público; las marcas son de sus dueños).
const BRANDS: &[(&str, &[u8])] = &[
    ("brands/youtube.svg", include_bytes!("../assets/brands/youtube.svg")),
    ("brands/twitch.svg", include_bytes!("../assets/brands/twitch.svg")),
    ("brands/facebook.svg", include_bytes!("../assets/brands/facebook.svg")),
    ("brands/kick.svg", include_bytes!("../assets/brands/kick.svg")),
    ("brands/x.svg", include_bytes!("../assets/brands/x.svg")),
    ("brands/instagram.svg", include_bytes!("../assets/brands/instagram.svg")),
    ("brands/tiktok.svg", include_bytes!("../assets/brands/tiktok.svg")),
    ("brands/linkedin.svg", include_bytes!("../assets/brands/linkedin.svg")),
];

/// Logo y color de marca de una plataforma; `None` para «personalizado» u otras (no se inventa un logo).
/// El color `None` significa «el del texto» (X y TikTok son negros/blancos según el tema).
pub fn brand(platform: &str) -> Option<(SharedString, Option<u32>)> {
    let color = match platform {
        "youtube" => Some(0xff0000),
        "twitch" => Some(0x9146ff),
        "facebook" => Some(0x1877f2),
        "kick" => Some(0x53fc18),
        "instagram" => Some(0xe4405f),
        "linkedin" => Some(0x0a66c2),
        "x" | "tiktok" => None,
        _ => return None,
    };
    Some((format!("brands/{platform}.svg").into(), color))
}

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some((_, bytes)) = OWN.iter().chain(BRANDS).find(|(p, _)| *p == path) {
            return Ok(Some(Cow::Borrowed(bytes)));
        }
        gpui_component_assets::Assets.load(path)
    }
    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        gpui_component_assets::Assets.list(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_own_icon_loads_and_is_an_svg() {
        for (path, _) in OWN {
            let data = Assets.load(path).unwrap().unwrap_or_else(|| panic!("{path}"));
            assert!(std::str::from_utf8(&data).unwrap().contains("<svg"), "{path}");
        }
    }
    #[test]
    fn every_known_platform_has_a_loadable_logo_and_custom_has_none() {
        for id in ["youtube", "twitch", "facebook", "kick", "x", "instagram", "tiktok", "linkedin"] {
            let (path, _) = brand(id).unwrap();
            assert!(Assets.load(&path).unwrap().is_some(), "{id}");
        }
        assert!(brand("custom").is_none());
    }
    #[test]
    fn library_icons_still_resolve() {
        assert!(Assets.load("icons/eye.svg").unwrap().is_some());
    }
}
