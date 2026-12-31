use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::Deserialize;
use wetype_common::WubiSolution;

use crate::ffi::{DictInfo, InitConfig, LogLevel, WetypeEngine};

const APP_VERSION: &str = env!("WETYPE_APP_VERSION");
const DEVICE_NAME: &str = "LINUX";
const OS_VERSION: &str = "10.0.19045";
const NATIVE_LOG_TARGET: &str = "wetype_backend::native";
const WUBI_DICT_TYPE: u32 = 524291;

struct CellDictInfo {
    path: PathBuf,
    kind: u32,
}

/// Built-in dictionary catalog supporting dynamic Wubi solution switching.
///
/// The three Wubi dictionaries (`swbd86.bin`, `swbd98.bin`, `swbdnc.bin`) share
/// `WUBI_DICT_TYPE` in `BuildIn/index.json` and overwrite each other when passed
/// together to `wxime_config_dict`. `DictCatalog` keeps them separated and
/// re-runs `wxime_config_dict` (followed by cell-dict re-registration) only
/// when a session requests a different scheme.
pub struct DictCatalog {
    work_dir: PathBuf,
    common_dicts: Vec<DictInfo>,
    wubi_dicts: [Option<DictInfo>; 3],
    cell_dicts: Vec<CellDictInfo>,
    active_wubi: Option<WubiSolution>,
}

impl DictCatalog {
    /// Ensure `solution`'s dictionary is active in the engine before creating
    /// a Wubi session. Already-open sessions retain their bound dictionaries.
    pub fn ensure_wubi_solution(
        &mut self,
        engine: &WetypeEngine,
        solution: WubiSolution,
    ) -> Result<()> {
        if self.active_wubi == Some(solution) {
            return Ok(());
        }
        let wubi_dict = self.wubi_dicts[wubi_index(solution)]
            .as_ref()
            .with_context(|| format!("Wubi dictionary for {solution:?} is unavailable"))?;

        let mut dicts = Vec::with_capacity(self.common_dicts.len() + 1);
        dicts.extend(self.common_dicts.iter().cloned());
        dicts.push(wubi_dict.clone());

        engine
            .config_dict(&dicts, &self.work_dir)
            .with_context(|| format!("wxime_config_dict rejected Wubi solution {solution:?}"))?;
        engine.clear_cell_dicts();
        register_cell_dicts(engine, &self.cell_dicts);
        self.active_wubi = Some(solution);
        tracing::info!(?solution, "switched Wubi dictionary");
        Ok(())
    }
}

pub fn initialize(
    engine: &mut WetypeEngine,
    engine_dir: &Path,
    work_dir: &Path,
) -> Result<DictCatalog> {
    engine
        .size_check()
        .context("engine ABI size check failed")?;

    std::fs::create_dir_all(work_dir)
        .with_context(|| format!("cannot create work dir {}", work_dir.display()))?;

    let config = InitConfig {
        log_callback: Some(log_callback),
        work_dir,
        app_version: APP_VERSION,
        device_name: DEVICE_NAME,
        os_version: OS_VERSION,
        package_config: 3,
    };

    engine.initialize(&config)?;
    tracing::info!("initialized engine");

    configure_dicts(engine, engine_dir, work_dir)
}

/// One entry of `BuildIn/index.json`, reduced to what the engine needs.
#[derive(Deserialize)]
struct DictEntry {
    name: String,
    #[serde(rename = "type")]
    kind: u32,
    version: u32,
    is_cell: bool,
}

fn wubi_index(solution: WubiSolution) -> usize {
    match solution {
        WubiSolution::Wubi86 => 0,
        WubiSolution::Wubi98 => 1,
        WubiSolution::NewCentury => 2,
    }
}

fn wubi_solution_from_filename(name: &str) -> Option<WubiSolution> {
    match name {
        "swbd86.bin" => Some(WubiSolution::Wubi86),
        "swbd98.bin" => Some(WubiSolution::Wubi98),
        "swbdnc.bin" => Some(WubiSolution::NewCentury),
        _ => None,
    }
}

/// Build and configure the initial dictionary set from `BuildIn/index.json`.
fn configure_dicts(
    engine: &WetypeEngine,
    engine_dir: &Path,
    work_dir: &Path,
) -> Result<DictCatalog> {
    let dict_dir = engine_dir.join("BuildIn");
    let index_path = dict_dir.join("index.json");

    let json = std::fs::read_to_string(&index_path)
        .with_context(|| format!("cannot read {}", index_path.display()))?;
    let entries: Vec<DictEntry> = serde_json::from_str(&json)
        .with_context(|| format!("failed to deserialize {}", index_path.display()))?;

    let mut common_dicts = Vec::new();
    let mut wubi_dicts: [Option<DictInfo>; 3] = [None, None, None];
    let mut cell_dicts = Vec::new();

    for entry in entries {
        if entry.is_cell {
            cell_dicts.push(CellDictInfo {
                path: dict_dir.join(&entry.name),
                kind: entry.kind,
            });
            continue;
        }
        let info = DictInfo {
            name: dict_dir.join(&entry.name),
            kind: entry.kind,
            version: entry.version,
        };
        if entry.kind == WUBI_DICT_TYPE {
            if let Some(solution) = wubi_solution_from_filename(&entry.name) {
                wubi_dicts[wubi_index(solution)] = Some(info);
            } else {
                tracing::warn!(name = %entry.name, "ignoring unrecognized Wubi dictionary");
            }
        } else {
            common_dicts.push(info);
        }
    }

    let initial_wubi = [
        WubiSolution::Wubi86,
        WubiSolution::Wubi98,
        WubiSolution::NewCentury,
    ]
    .into_iter()
    .find(|&s| wubi_dicts[wubi_index(s)].is_some());

    let mut initial_dicts =
        Vec::with_capacity(common_dicts.len() + usize::from(initial_wubi.is_some()));
    initial_dicts.extend(common_dicts.iter().cloned());
    if let Some(solution) = initial_wubi
        && let Some(dict) = &wubi_dicts[wubi_index(solution)]
    {
        initial_dicts.push(dict.clone());
    }

    engine
        .config_dict(&initial_dicts, work_dir)
        .context("wxime_config_dict rejected the dictionary set")?;

    register_cell_dicts(engine, &cell_dicts);

    tracing::info!(
        dicts = initial_dicts.len(),
        cells = cell_dicts.len(),
        wubi = ?initial_wubi,
        "dictionaries loaded"
    );

    Ok(DictCatalog {
        work_dir: work_dir.to_path_buf(),
        common_dicts,
        wubi_dicts,
        cell_dicts,
        active_wubi: initial_wubi,
    })
}

fn register_cell_dicts(engine: &WetypeEngine, cells: &[CellDictInfo]) {
    for cell in cells {
        if let Err(err) = engine.add_cell_dict(&cell.path, cell.kind) {
            tracing::warn!(path = %cell.path.display(), kind = cell.kind, %err, "add_cell_dict rejected");
        }
    }
}

/// Thread-safe engine log sink (`InitConfig::log_callback`), invoked from engine worker
/// threads. Maps `Fatal`/`Error` to `error!` and demotes lower levels to `debug!`.
fn log_callback(level: LogLevel, msg: &str) {
    match level {
        LogLevel::Fatal | LogLevel::Error => {
            tracing::error!(target: NATIVE_LOG_TARGET, "{msg}")
        }
        _ => tracing::debug!(target: NATIVE_LOG_TARGET, "{msg}"),
    }
}
