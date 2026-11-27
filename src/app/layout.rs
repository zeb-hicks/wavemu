use std::{
    collections::HashSet,
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

use gpui_kit::component::dock::{DockAreaState, DockPlacement, PanelInfo, PanelState};

use super::ui::DockView;

const LAYOUT_VERSION: usize = 1;

pub(super) fn path() -> Result<PathBuf, String> {
    dirs::config_dir()
        .map(|dir| dir.join("wavemu").join("layout.json"))
        .ok_or_else(|| "Could not locate the user configuration directory.".to_owned())
}

pub(super) fn read(path: &Path) -> Result<Option<DockAreaState>, String> {
    let data = match fs::read(path) {
        Ok(data) => data,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("Could not read layout {}: {error}", path.display())),
    };
    let state: DockAreaState = serde_json::from_slice(&data)
        .map_err(|error| format!("Invalid layout {}: {error}", path.display()))?;
    validate(&state).map_err(|error| format!("Invalid layout {}: {error}", path.display()))?;
    Ok(Some(state))
}

fn validate(state: &DockAreaState) -> Result<(), String> {
    if state.version != Some(LAYOUT_VERSION) {
        return Err("unsupported layout version".to_owned());
    }
    let mut names = HashSet::new();
    validate_node(&state.center, &mut names)?;
    for (dock, placement) in [
        (&state.left_dock, DockPlacement::Left),
        (&state.right_dock, DockPlacement::Right),
        (&state.bottom_dock, DockPlacement::Bottom),
    ] {
        if let Some(dock) = dock {
            let size: f32 = dock.size().into();
            if dock.placement() != placement || !size.is_finite() || size < 0. {
                return Err("invalid dock placement or size".to_owned());
            }
            validate_node(dock.panel(), &mut names)?;
        }
    }
    Ok(())
}

fn validate_node(node: &PanelState, names: &mut HashSet<String>) -> Result<(), String> {
    match &node.info {
        PanelInfo::Stack { sizes, axis } if node.panel_name == "StackPanel" => {
            if *axis > 1
                || sizes.len() != node.children.len()
                || sizes.iter().any(|size| {
                    let size: f32 = (*size).into();
                    !size.is_finite() || size < 0.
                })
            {
                return Err("invalid split".to_owned());
            }
            for child in &node.children {
                validate_node(child, names)?;
            }
        }
        PanelInfo::Tabs { active_index } if node.panel_name == "TabPanel" => {
            if !node.children.is_empty() && *active_index >= node.children.len() {
                return Err("invalid active tab".to_owned());
            }
            for child in &node.children {
                if !matches!(child.info, PanelInfo::Panel(_)) {
                    return Err("invalid tab contents".to_owned());
                }
                validate_node(child, names)?;
            }
        }
        PanelInfo::Panel(_) if node.children.is_empty() => {
            if !DockView::ALL
                .into_iter()
                .any(|view| view.name() == node.panel_name)
                || !names.insert(node.panel_name.clone())
            {
                return Err(format!("unknown or duplicate panel {}", node.panel_name));
            }
        }
        _ => return Err("invalid panel structure".to_owned()),
    }
    Ok(())
}

pub(super) fn write(path: &Path, state: &DockAreaState) -> Result<(), String> {
    let data = serde_json::to_vec_pretty(state)
        .map_err(|error| format!("Could not encode layout: {error}"))?;
    let parent = path
        .parent()
        .ok_or_else(|| "Invalid layout path.".to_owned())?;
    fs::create_dir_all(parent)
        .map_err(|error| format!("Could not create {}: {error}", parent.display()))?;
    let temporary = path.with_extension(format!("{}.tmp", std::process::id()));
    let result = fs::write(&temporary, data).and_then(|_| fs::rename(&temporary, path));
    if let Err(error) = result {
        let mut message = format!("Could not save layout {}: {error}", path.display());
        if let Err(cleanup) = fs::remove_file(&temporary)
            && cleanup.kind() != ErrorKind::NotFound
        {
            message.push_str(&format!(
                "; could not remove temporary file {}: {cleanup}",
                temporary.display()
            ));
        }
        return Err(message);
    }
    Ok(())
}
