use crate::{catalog::wide, layout::GridSize};
use serde::{Deserialize, Serialize};
use std::{
    env, fs, io,
    path::{Path, PathBuf},
};
use windows_sys::Win32::Storage::FileSystem::{
    MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct Preferences {
    #[serde(flatten)]
    pub grid: GridSize,
    pub sort: u8,
    pub descending: bool,
    pub filter: u8,
    pub screen_top: bool,
    pub tile_background: bool,
    pub tile_border: bool,
    pub show_item_type: bool,
    pub show_search: bool,
    pub rounded_icons: bool,
    pub show_shortcut_arrow: bool,
    pub single_click_open: bool,
    pub hide_after_open: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            grid: GridSize::new(6, 6),
            sort: 0,
            descending: false,
            filter: 0,
            screen_top: true,
            tile_background: true,
            tile_border: true,
            show_item_type: true,
            show_search: true,
            rounded_icons: false,
            show_shortcut_arrow: true,
            single_click_open: false,
            hide_after_open: true,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct SavedPreferences {
    slots: Option<u16>,
    columns: Option<u16>,
    rows: Option<u16>,
    sort: Option<u8>,
    descending: Option<bool>,
    filter: Option<u8>,
    screen_top: Option<bool>,
    screen_edge: Option<bool>,
    tile_background: Option<bool>,
    tile_border: Option<bool>,
    show_item_type: Option<bool>,
    show_search: Option<bool>,
    rounded_icons: Option<bool>,
    show_shortcut_arrow: Option<bool>,
    single_click_open: Option<bool>,
    hide_after_open: Option<bool>,
}

fn location() -> Option<PathBuf> {
    Some(env::home_dir()?.join(".lattice").join("settings.json"))
}

fn legacy_location() -> Option<PathBuf> {
    Some(
        PathBuf::from(env::var_os("LOCALAPPDATA")?)
            .join("DesktopGridPanel")
            .join("settings.json"),
    )
}

impl Preferences {
    pub fn load() -> Self {
        location().map_or_else(Self::default, |path| {
            let previous =
                env::home_dir().map(|home| home.join(".desktop-grid-panel").join("settings.json"));
            Self::load_from(
                &path,
                [previous.as_deref(), legacy_location().as_deref()]
                    .into_iter()
                    .flatten(),
            )
        })
    }

    pub fn save(self) -> io::Result<()> {
        let path = location()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "User profile directory"))?;
        self.write_to(&path, MOVEFILE_REPLACE_EXISTING)
    }

    fn load_from<'a>(path: &Path, legacy: impl IntoIterator<Item = &'a Path>) -> Self {
        match fs::read(path) {
            Ok(bytes) => Self::parse(&bytes).unwrap_or_default(),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let Some(prefs) = legacy
                    .into_iter()
                    .find_map(|old| Self::parse(&fs::read(old).ok()?))
                else {
                    return Self::default();
                };
                let _ = prefs.write_to(path, 0);
                prefs
            }
            Err(_) => Self::default(),
        }
    }

    fn parse(bytes: &[u8]) -> Option<Self> {
        let prefs: SavedPreferences = serde_json::from_slice(bytes).ok()?;
        let square = prefs.slots.unwrap_or(6);
        Some(Self {
            grid: GridSize::new(
                prefs.columns.unwrap_or(square),
                prefs.rows.unwrap_or(square),
            ),
            sort: prefs.sort.unwrap_or_default().min(2),
            descending: prefs.descending.unwrap_or_default(),
            filter: prefs.filter.unwrap_or_default().min(3),
            screen_top: prefs.screen_top.or(prefs.screen_edge).unwrap_or(true),
            tile_background: prefs.tile_background.unwrap_or(true),
            tile_border: prefs.tile_border.unwrap_or(true),
            show_item_type: prefs.show_item_type.unwrap_or(true),
            show_search: prefs.show_search.unwrap_or(true),
            rounded_icons: prefs.rounded_icons.unwrap_or_default(),
            show_shortcut_arrow: prefs.show_shortcut_arrow.unwrap_or(true),
            single_click_open: prefs.single_click_open.unwrap_or_default(),
            hide_after_open: prefs.hide_after_open.unwrap_or(true),
        })
    }

    fn write_to(self, path: &Path, flags: u32) -> io::Result<()> {
        fs::create_dir_all(path.parent().unwrap())?;
        let temporary = path.with_extension("tmp");
        fs::write(&temporary, serde_json::to_vec(&self)?)?;
        if unsafe {
            MoveFileExW(
                wide(&temporary).as_ptr(),
                wide(path).as_ptr(),
                flags | MOVEFILE_WRITE_THROUGH,
            )
        } == 0
        {
            let error = io::Error::last_os_error();
            let _ = fs::remove_file(temporary);
            return Err(error);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_previous_release_settings() {
        let previous = Preferences::parse(
            br#"{"Slots":10,"Sort":2,"Descending":true,"Filter":3,"ScreenEdge":false}"#,
        )
        .unwrap();
        assert_eq!(
            previous,
            Preferences {
                grid: GridSize::new(10, 10),
                sort: 2,
                descending: true,
                filter: 3,
                screen_top: false,
                tile_background: true,
                tile_border: true,
                show_item_type: true,
                show_search: true,
                rounded_icons: false,
                show_shortcut_arrow: true,
                single_click_open: false,
                hide_after_open: true,
            }
        );
    }

    #[test]
    fn migrates_once_and_prefers_the_home_settings() -> io::Result<()> {
        let temp = env::temp_dir().join(format!("desktop-grid-settings-{}", std::process::id()));
        fs::create_dir(&temp)?;
        let legacy = temp.join("old.json");
        let previous = temp.join(".desktop-grid-panel").join("settings.json");
        let current = temp.join(".lattice").join("settings.json");
        let original = Preferences {
            grid: GridSize::new(12, 12),
            ..Default::default()
        };
        original.write_to(&legacy, 0)?;
        let most_recent = Preferences {
            show_search: false,
            ..original
        };
        most_recent.write_to(&previous, 0)?;

        assert_eq!(
            Preferences::load_from(&current, [previous.as_path(), legacy.as_path()]),
            most_recent
        );
        assert_eq!(Preferences::parse(&fs::read(&current)?), Some(most_recent));
        let updated = Preferences {
            grid: GridSize::new(16, 8),
            tile_border: false,
            show_item_type: false,
            show_search: false,
            rounded_icons: true,
            show_shortcut_arrow: false,
            single_click_open: true,
            hide_after_open: false,
            ..original
        };
        updated.write_to(&current, MOVEFILE_REPLACE_EXISTING)?;
        assert_eq!(
            Preferences::load_from(&current, [previous.as_path(), legacy.as_path()]),
            updated
        );
        assert_eq!(Preferences::parse(&fs::read(&previous)?), Some(most_recent));
        assert_eq!(Preferences::parse(&fs::read(&legacy)?), Some(original));

        fs::remove_file(legacy)?;
        fs::remove_file(&previous)?;
        fs::remove_dir(previous.parent().unwrap())?;
        fs::remove_file(&current)?;
        fs::remove_dir(current.parent().unwrap())?;
        fs::remove_dir(temp)
    }
}
