//! Automatic markers depend only on the checkout. Save just the user's overrides.

use gpui_kit::assets::IconName;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::Path;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct MarkerOverrides {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<Color>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<ProjectIcon>,
}

impl MarkerOverrides {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn resolve(self, automatic: ProjectMarker) -> ProjectMarker {
        ProjectMarker {
            color: self.color.unwrap_or(automatic.color),
            icon: self.icon.unwrap_or(automatic.icon),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ProjectMarker {
    pub color: Color,
    pub icon: ProjectIcon,
}

impl ProjectMarker {
    pub fn for_folder(path: &Path, ssh_host: Option<&str>) -> Self {
        // A NUL separates the optional host from the stored path unambiguously.
        let digest = Sha256::new()
            .chain_update(ssh_host.unwrap_or_default())
            .chain_update([0])
            .chain_update(path.as_os_str().as_encoded_bytes())
            .finalize();
        Self::from_bytes(digest[0], digest[1])
    }

    fn from_bytes(color: u8, icon: u8) -> Self {
        // Independent bytes allow every combination. Keep both slot orders stable.
        Self {
            color: Color::ALL[usize::from(color) % Color::ALL.len()],
            icon: ProjectIcon::ALL[usize::from(icon) % ProjectIcon::ALL.len()],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Color {
    Blue,
    Violet,
    Teal,
    Orange,
    Rose,
    Lime,
    Cyan,
    Gold,
    Indigo,
    Orchid,
    Mint,
    Copper,
    Coral,
    Green,
    Sky,
    Sand,
}

impl Color {
    pub const ALL: [Self; 16] = [
        Self::Blue,
        Self::Violet,
        Self::Teal,
        Self::Orange,
        Self::Rose,
        Self::Lime,
        Self::Cyan,
        Self::Gold,
        Self::Indigo,
        Self::Orchid,
        Self::Mint,
        Self::Copper,
        Self::Coral,
        Self::Green,
        Self::Sky,
        Self::Sand,
    ];

    pub fn swatch(self) -> (&'static str, u32, u32) {
        // Label, light theme, dark theme.
        match self {
            Self::Blue => ("Blue", 0x1269b2, 0x75bbff),
            Self::Violet => ("Violet", 0x8140bb, 0xc59bff),
            Self::Teal => ("Teal", 0x00796a, 0x5cd9b4),
            Self::Orange => ("Orange", 0xad4a21, 0xffab7b),
            Self::Rose => ("Rose", 0xb52e69, 0xff8eb9),
            Self::Lime => ("Lime", 0x51750f, 0xb6d977),
            Self::Cyan => ("Cyan", 0x00748f, 0x58d8ef),
            Self::Gold => ("Gold", 0x886005, 0xf2cd67),
            Self::Indigo => ("Indigo", 0x484eb6, 0xa2aaff),
            Self::Orchid => ("Orchid", 0x9d359c, 0xe7a1f2),
            Self::Mint => ("Mint", 0x137856, 0x94ebc7),
            Self::Copper => ("Copper", 0x985732, 0xe39c69),
            Self::Coral => ("Coral", 0xb43e42, 0xff918a),
            Self::Green => ("Green", 0x237333, 0x79d989),
            Self::Sky => ("Sky", 0x086c99, 0x8ddaff),
            Self::Sand => ("Sand", 0x80622e, 0xe7c699),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ProjectIcon {
    Folder,
    Code,
    Globe,
    Server,
    Book,
    Cloud,
    Package,
    Shop,
    Rocket,
    Star,
    Database,
    Flame,
    Pine,
    Coffee,
    Bolt,
    Heart,
}

impl ProjectIcon {
    pub const ALL: [Self; 16] = [
        Self::Folder,
        Self::Code,
        Self::Globe,
        Self::Server,
        Self::Book,
        Self::Cloud,
        Self::Package,
        Self::Shop,
        Self::Rocket,
        Self::Star,
        Self::Database,
        Self::Flame,
        Self::Pine,
        Self::Coffee,
        Self::Bolt,
        Self::Heart,
    ];

    pub fn symbol(self, open: bool) -> (&'static str, IconName) {
        match self {
            Self::Folder if open => ("Folder", IconName::FolderOpen),
            Self::Folder => ("Folder", IconName::Folder),
            Self::Code => ("Code", IconName::Code),
            Self::Globe => ("Globe", IconName::Globe),
            Self::Server => ("Server", IconName::Server),
            Self::Book => ("Book", IconName::BookOpen),
            Self::Cloud => ("Cloud", IconName::Cloud),
            Self::Package => ("Package", IconName::Package),
            Self::Shop => ("Shop", IconName::ShoppingBag),
            Self::Rocket => ("Rocket", IconName::Rocket),
            Self::Star => ("Star", IconName::Star),
            Self::Database => ("Database", IconName::Database),
            Self::Flame => ("Flame", IconName::Flame),
            Self::Pine => ("Pine", IconName::TreePine),
            Self::Coffee => ("Coffee", IconName::Coffee),
            Self::Bolt => ("Bolt", IconName::Zap),
            Self::Heart => ("Heart", IconName::Heart),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn automatic_markers_are_stable_across_profiles_and_releases() {
        for (path, host, color, icon) in [
            ("/work/api", None, Color::Violet, ProjectIcon::Star),
            ("/other/api", None, Color::Blue, ProjectIcon::Shop),
            (
                "/work/api",
                Some("alice@host"),
                Color::Teal,
                ProjectIcon::Book,
            ),
        ] {
            assert_eq!(
                ProjectMarker::for_folder(Path::new(path), host),
                ProjectMarker { color, icon }
            );
        }
    }

    #[test]
    fn automatic_markers_cover_all_256_visual_combinations() {
        let mut light = std::collections::HashSet::new();
        let mut dark = std::collections::HashSet::new();
        for color in 0..16 {
            for icon in 0..16 {
                let marker = ProjectMarker::from_bytes(color, icon);
                let (_, light_color, dark_color) = marker.color.swatch();
                let symbol = marker.icon.symbol(false).1;
                assert!(light.insert((light_color, symbol)));
                assert!(dark.insert((dark_color, symbol)));
            }
        }
    }

    #[test]
    fn only_folder_icons_change_on_expand() {
        for icon in ProjectIcon::ALL {
            assert_eq!(
                icon.symbol(true) != icon.symbol(false),
                icon == ProjectIcon::Folder
            );
        }
    }
}
