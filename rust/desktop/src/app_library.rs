use std::{
    collections::{BTreeMap, BTreeSet, HashMap, VecDeque},
    fs::{self, File},
    io::Read,
    os::windows::{ffi::OsStrExt, fs::MetadataExt},
    path::{Path, PathBuf},
    sync::OnceLock,
};

use serde_json::{Value, json};
use windows::{
    Win32::{
        Foundation::{HLOCAL, HWND, LocalFree},
        Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES,
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
            CoTaskMemFree, CoUninitialize, IBindCtx, IPersistFile,
        },
        UI::{
            Controls::{IImageList, ILD_TRANSPARENT},
            Shell::*,
            WindowsAndMessaging::{DestroyIcon, HICON},
        },
    },
    core::{Interface, PCWSTR, PWSTR, w},
};

use crate::{
    Result, apps,
    desktop::{launch_shortcut, stable_key},
};

#[cfg(test)]
const FILE: &str = "app-center.json";
const DEFAULT_CATEGORIES: &[&str] = &["未分类", "游戏", "学习", "工作", "娱乐", "其他"];
const LIMIT: usize = 8192;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    App,
    Packaged,
    File,
    Directory,
    Collection,
    Action,
}

#[derive(Clone)]
pub struct Entry {
    pub id: String,
    pub title: String,
    pub path: PathBuf,
    pub target: PathBuf,
    pub kind: Kind,
    pub available: bool,
    pub initials: String,
    pub search: String,
}

impl Entry {
    fn from_path(path: PathBuf) -> Option<Self> {
        let directory = path.is_dir();
        let title = crate::catalog_selection::item_title(&path, directory)?;
        let extension = extension(&path);
        let kind = if directory {
            Kind::Directory
        } else if is_app(&extension) {
            Kind::App
        } else {
            Kind::File
        };
        let (target, arguments) = if !directory && extension == "lnk" {
            apps::shortcut_target(&path).unwrap_or_else(|| (path.clone(), String::new()))
        } else {
            (path.clone(), String::new())
        };
        let available = path.exists() && (target == path || target.exists());
        let id = identity(&target, &arguments);
        Some(Self {
            id,
            title,
            path,
            target,
            kind,
            available,
            initials: String::new(),
            search: String::new(),
        })
    }

    fn packaged(id: &str, title: String) -> Self {
        let path = PathBuf::from(format!(r"shell:AppsFolder\{id}"));
        Self {
            id: identity(&path, ""),
            title,
            path: path.clone(),
            target: path,
            kind: Kind::Packaged,
            available: true,
            initials: String::new(),
            search: String::new(),
        }
    }

    fn collection(folder: &Collection) -> Self {
        let mut entry = Self {
            id: folder.id.clone(),
            title: folder.name.clone(),
            path: PathBuf::new(),
            target: PathBuf::new(),
            kind: Kind::Collection,
            available: true,
            initials: String::new(),
            search: String::new(),
        };
        entry.index("");
        entry
    }

    pub fn launch(&self, owner: HWND) -> Result<()> {
        match self.kind {
            Kind::Packaged => crate::local_tools::shell(owner, &self.path.to_string_lossy()),
            Kind::Action if self.id == "action:windows" => {
                crate::local_tools::shell(owner, "ms-settings:")
            }
            Kind::Action if self.id == "action:explorer" => {
                crate::local_tools::shell(owner, "shell:MyComputerFolder")
            }
            Kind::Action if self.id == "action:tasks" => {
                crate::local_tools::shell(owner, "taskmgr.exe")
            }
            Kind::Action => Err("未识别的系统操作".into()),
            _ if !self.path.exists() || (self.target != self.path && !self.target.exists()) => {
                Err("入口已移除，请重新定位。".into())
            }
            _ if extension(&self.path) == "lnk" => launch_shortcut(owner, &self.path),
            _ => crate::local_tools::shell(owner, &self.path.to_string_lossy()),
        }
    }

    pub fn pin_path(&self, root: &Path) -> Result<PathBuf> {
        if !self.available || matches!(self.kind, Kind::Action | Kind::Collection) {
            return Err("此项目当前不能固定".into());
        }
        let target = self.pin_destination(root);
        if target == self.path {
            return Ok(target);
        }
        let directory = target.parent().ok_or("固定入口缺少目录。")?;
        fs::create_dir_all(directory)?;
        let _apartment = Apartment::enter();
        unsafe {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            if self.kind == Kind::Packaged
                || matches!(extension(&self.path).as_str(), "url" | "appref-ms")
            {
                let id = parse_id(&self.path)?;
                link.SetIDList(id.0)?;
            } else {
                link.SetPath(PCWSTR(wide(&self.path).as_ptr()))?;
                if let Some(parent) = self.path.parent() {
                    link.SetWorkingDirectory(PCWSTR(wide(parent).as_ptr()))?;
                }
            }
            let comment: Vec<_> = self.title.encode_utf16().chain([0]).collect();
            link.SetDescription(PCWSTR(comment.as_ptr()))?;
            if !target.is_file() {
                let temporary = tempfile::Builder::new()
                    .suffix(".lnk")
                    .tempfile_in(directory)?
                    .into_temp_path();
                link.cast::<IPersistFile>()?
                    .Save(PCWSTR(wide(&temporary).as_ptr()), true)?;
                temporary.persist_noclobber(&target)?;
            }
        }
        Ok(target)
    }

    pub fn pin_destination(&self, root: &Path) -> PathBuf {
        if extension(&self.path) == "lnk" {
            self.path.clone()
        } else {
            let label: String = self
                .title
                .chars()
                .take(72)
                .map(|character| {
                    if character.is_control() || "<>:\"/\\|?*".contains(character) {
                        '_'
                    } else {
                        character
                    }
                })
                .collect();
            let label = label.trim_matches([' ', '.']);
            let prefix = label
                .split('.')
                .next()
                .unwrap_or_default()
                .to_ascii_uppercase();
            let reserved = matches!(prefix.as_str(), "CON" | "PRN" | "AUX" | "NUL")
                || ["COM", "LPT"]
                    .into_iter()
                    .filter_map(|name| prefix.strip_prefix(name))
                    .any(|suffix| {
                        matches!(
                            suffix,
                            "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                        )
                    });
            let label = if label.is_empty() {
                "应用快捷方式".into()
            } else if reserved {
                format!("_{label}")
            } else {
                label.to_owned()
            };
            root.join("app-center-pins")
                .join(format!("{:016x}", stable_key(&self.id)))
                .join(format!("{label}.lnk"))
        }
    }

    pub fn matches_pin(&self, root: &Path, path: &Path) -> bool {
        let owned = self.pin_destination(root);
        let (one, two) = if owned == self.path {
            (Some(owned.as_path()), Some(path))
        } else {
            (owned.parent(), path.parent())
        };
        one.zip(two).is_some_and(|(one, two)| {
            one.to_string_lossy()
                .eq_ignore_ascii_case(&two.to_string_lossy())
        })
    }

    pub fn index(&mut self, alias: &str) {
        let source = format!("{} {alias}", self.title).to_lowercase();
        let mut spell = String::new();
        let mut initial = String::new();
        let mut previous = ' ';
        for ch in source.chars() {
            if let Some(text) = pinyin().get(&ch) {
                let spelling = if ch == '乐' && previous == '音' {
                    "yue"
                } else {
                    *text
                };
                spell.push_str(spelling);
                initial.push(spelling.as_bytes()[0] as char);
            } else {
                spell.push(ch);
                if ch.is_alphanumeric() {
                    initial.push(ch);
                }
            }
            previous = ch;
        }
        self.search = format!("{source} {spell}");
        self.initials = initial;
    }

    pub fn rank(&self, query: &str) -> Option<u32> {
        let title = self.title.to_lowercase();
        let mut score = 0;
        for word in query.split_whitespace() {
            score += if title == word {
                1000
            } else if title.starts_with(word) {
                700
            } else if self.initials.starts_with(word) {
                500
            } else if self.search.contains(word) || self.initials.contains(word) {
                350
            } else {
                let mut query = word.chars().peekable();
                for ch in self.search.chars() {
                    if query.peek() == Some(&ch) {
                        query.next();
                    }
                }
                if query.peek().is_some() {
                    return None;
                }
                100
            };
        }
        Some(score)
    }
}

fn pinyin() -> &'static HashMap<char, &'static str> {
    static PINYIN: OnceLock<HashMap<char, &'static str>> = OnceLock::new();
    PINYIN.get_or_init(|| {
        include_str!("../../../src/LiquidDesktop/app-center-pinyin.txt")
            .lines()
            .filter(|line| !line.starts_with('#'))
            .filter_map(|line| {
                let (character, reading) = line.split_once('\t')?;
                (!reading.is_empty()).then_some((character.chars().next()?, reading))
            })
            .collect()
    })
}

fn extension(path: &Path) -> String {
    path.extension()
        .and_then(|name| name.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
}

fn is_app(extension: &str) -> bool {
    matches!(extension, "lnk" | "url" | "exe" | "appref-ms")
}

fn origin_args<'a>(basename: &str, args: &'a str) -> &'a str {
    // This affects library identity only. Launch and pin keep the original command.
    let exact: &[&str] = match basename {
        "jianyingpro.exe" => &["--src1", "--src3"],
        "lefile.exe" => &["-origin=desktop", "-origin=startmenu"],
        "slbrowser.exe" => &["--from=desktopshortcut", "--from=startmenu"],
        "lzmain.exe" => &["--from=desktop", "--from=startmenu"],
        "lenovoappstorenotify.exe" => &["-c shortcut_desktop", "-c shortcut_startmenu"],
        "thunderstart.exe" => &["-StartType:DesktopIcon", "-StartType:StartMenu"],
        _ => &[],
    };
    if exact.contains(&args) {
        return "";
    }
    let prefixes: &[&str] = match basename {
        "quark.exe" | "quark_cloud_drive.exe" => {
            &["--launch-from=desktopicon", "--launch-from=startmenu"]
        }
        "chrome.exe" | "chrome_proxy.exe" => &[
            "--source-shortcut-location=desktop",
            "--source-shortcut-location=start-menu",
        ],
        _ => &[],
    };
    for prefix in prefixes {
        if let Some(rest) = args.strip_prefix(prefix) {
            if rest.is_empty() || rest.starts_with(char::is_whitespace) {
                return rest.trim_start();
            }
        }
    }
    if basename == "marvislauncher.exe"
        && matches!(
            args,
            "--from \"2\" --launch-proc-name \"Marvis.exe\""
                | "--from \"4\" --launch-proc-name \"Marvis.exe\""
        )
    {
        return "--launch-proc-name \"Marvis.exe\"";
    }
    if basename == "ksolaunch.exe"
        && matches!(
            args,
            "/prometheus /fromksolaunch /from=desktop_shortcut"
                | "/prometheus /fromksolaunch /from=startmenu"
        )
    {
        return "/prometheus /fromksolaunch";
    }
    args
}

fn identity(path: &Path, args: &str) -> String {
    let canonical = crate::catalog_selection::identity_path(path);
    let path_key = canonical.to_string_lossy();
    let raw = path_key
        .trim_start_matches(r"\\?\")
        .replace('/', "\\")
        .to_lowercase();
    let basename = raw.rsplit('\\').next().unwrap_or_default();
    let args = origin_args(basename, args.trim());
    if args.is_empty() && extension(path) == "url" {
        if let Some(url) = internet_shortcut(path) {
            return format!("url:\n{url}");
        }
    }
    // Browser profile and app ID remain part of the identity of each installed PWA.
    if matches!(
        basename,
        "chrome.exe" | "chrome_proxy.exe" | "msedge.exe" | "msedge_proxy.exe"
    ) && let Some(args) = browser_arguments(args)
    {
        return format!(
            "{raw}\n{}",
            serde_json::to_string(&args).unwrap_or_default()
        );
    }
    format!("{raw}\n{args}")
}

fn browser_arguments(args: &str) -> Option<Vec<String>> {
    let wide: Vec<_> = format!("browser.exe {args}")
        .encode_utf16()
        .chain([0])
        .collect();
    let mut count = 0;
    unsafe {
        let pointer = CommandLineToArgvW(PCWSTR(wide.as_ptr()), &mut count);
        if pointer.is_null() {
            return None;
        }
        let result: Vec<_> = std::slice::from_raw_parts(pointer, count.max(0) as usize)
            .iter()
            .skip(1)
            .filter_map(|arg| (*arg).to_string().ok())
            .filter(|arg| {
                !matches!(
                    arg.as_str(),
                    "--source-shortcut-location=desktop" | "--source-shortcut-location=start-menu"
                )
            })
            .collect();
        let _ = LocalFree(Some(HLOCAL(pointer.cast())));
        Some(result)
    }
}

fn internet_shortcut(path: &Path) -> Option<String> {
    let mut bytes = Vec::new();
    File::open(path)
        .ok()?
        .take(32 * 1024 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > 32 * 1024 {
        return None;
    }
    let contents = if let Some(utf16) = bytes.strip_prefix(&[0xff, 0xfe]) {
        let units: Vec<_> = utf16
            .chunks_exact(2)
            .map(|unit| u16::from_le_bytes([unit[0], unit[1]]))
            .collect();
        std::borrow::Cow::Owned(String::from_utf16_lossy(&units))
    } else {
        String::from_utf8_lossy(&bytes)
    };
    let mut section = false;
    for line in contents
        .trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim)
    {
        if line.starts_with('[') {
            section = line.eq_ignore_ascii_case("[InternetShortcut]");
            continue;
        }
        if let Some((key, value)) = line.split_once('=') {
            let value = value.trim();
            if section
                && key.trim().eq_ignore_ascii_case("URL")
                && (value.starts_with("https://") || value.starts_with("http://"))
                && value.len() <= 2048
                && !value.chars().any(char::is_whitespace)
            {
                return Some(value.into());
            }
        }
    }
    None
}

pub(crate) struct Apartment(bool);
impl Apartment {
    pub(crate) fn enter() -> Self {
        Self(unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok() })
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        if self.0 {
            unsafe {
                CoUninitialize();
            }
        }
    }
}

fn take_wide(pointer: PWSTR) -> Option<String> {
    unsafe {
        let value = pointer.to_string();
        CoTaskMemFree(Some(pointer.0.cast()));
        value.ok()
    }
}

fn roots() -> impl Iterator<Item = (PathBuf, bool)> {
    [
        (&FOLDERID_StartMenu, true),
        (&FOLDERID_Desktop, false),
        (&FOLDERID_CommonStartMenu, true),
        (&FOLDERID_PublicDesktop, false),
    ]
    .into_iter()
    .filter_map(|(id, menu)| {
        let found = unsafe { SHGetKnownFolderPath(id, KNOWN_FOLDER_FLAG(0), None) }.ok()?;
        let path = PathBuf::from(take_wide(found)?);
        (!path.to_string_lossy().starts_with(r"\\")).then_some((path, menu))
    })
}

fn packaged() -> Vec<Entry> {
    unsafe {
        let Some(list) = SHCreateItemFromParsingName::<_, _, IShellItem>(
            w!("shell:AppsFolder"),
            None::<&IBindCtx>,
        )
        .and_then(|folder| {
            folder.BindToHandler::<_, IEnumShellItems>(None::<&IBindCtx>, &BHID_EnumItems)
        })
        .ok() else {
            return Vec::new();
        };
        let mut items = Vec::new();
        for _ in 0..LIMIT {
            let mut item = [None];
            if list.Next(&mut item, None).is_err() {
                break;
            }
            let Some(item) = item[0].take() else {
                break;
            };
            let Some(source) = item
                .GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING)
                .ok()
                .and_then(take_wide)
            else {
                continue;
            };
            let id = source.rsplit('\\').next().unwrap_or_default();
            if !id.contains('!')
                || id.len() > 192
                || !id
                    .bytes()
                    .all(|ch| ch.is_ascii_alphanumeric() || b"._-!".contains(&ch))
            {
                continue;
            }
            if let Some(title) = item
                .GetDisplayName(SIGDN_NORMALDISPLAY)
                .ok()
                .and_then(take_wide)
            {
                items.push(Entry::packaged(id, title));
            }
        }
        items
    }
}

pub fn discover(added: &[PathBuf]) -> Vec<Entry> {
    let _apartment = Apartment::enter();
    discover_sources(added, roots(), packaged)
}

// Keep the complete scan path testable without enumerating a real Start Menu,
// Desktop or AppsFolder. The shell enumerator runs at the original point in the scan.
fn discover_sources(
    added: &[PathBuf],
    roots: impl IntoIterator<Item = (PathBuf, bool)>,
    packaged: impl FnOnce() -> Vec<Entry>,
) -> Vec<Entry> {
    let mut entries = BTreeMap::new();
    let mut add = |path| {
        if let Some(entry) = Entry::from_path(path) {
            entries
                .entry(entry.id.clone())
                .and_modify(|prior: &mut Entry| {
                    if !prior.available && entry.available {
                        *prior = entry.clone();
                    }
                })
                .or_insert(entry);
        }
    };
    added.iter().take(LIMIT).cloned().for_each(&mut add);
    let mut visited = 0;
    for (root, menu) in roots {
        let mut queue = VecDeque::from([(root, 0)]);
        while let Some((folder, depth)) = queue.pop_front() {
            let Ok(files) = fs::read_dir(&folder) else {
                continue;
            };
            for file in files.flatten() {
                visited += 1;
                if visited > LIMIT {
                    break;
                }
                let path = file.path();
                if path
                    .file_name()
                    .is_some_and(|name| name.eq_ignore_ascii_case("desktop.ini"))
                {
                    continue;
                }
                let Ok(kind) = file.file_type() else {
                    continue;
                };
                let regular_dir = kind.is_dir()
                    && file
                        .metadata()
                        .is_ok_and(|data| data.file_attributes() & 0x400 == 0);
                if regular_dir && menu && depth < 12 {
                    queue.push_back((path, depth + 1));
                } else if !menu && (regular_dir || kind.is_file())
                    || kind.is_file() && is_app(&extension(&path))
                {
                    add(path);
                }
            }
            if visited > LIMIT {
                break;
            }
        }
    }
    for entry in packaged() {
        entries.entry(entry.id.clone()).or_insert(entry);
    }
    let mut entries: Vec<_> = entries.into_values().collect();
    entries.extend(
        [
            ("action:windows", "Windows 设置"),
            ("action:tasks", "任务管理器"),
            ("action:explorer", "文件资源管理器"),
            ("action:settings", "PrismGlass 设置"),
        ]
        .into_iter()
        .map(|(id, title)| Entry {
            id: id.into(),
            title: title.into(),
            path: PathBuf::new(),
            target: PathBuf::new(),
            kind: Kind::Action,
            available: true,
            initials: String::new(),
            search: String::new(),
        }),
    );
    for entry in &mut entries {
        entry.index("");
    }
    entries.sort_by_key(|entry| entry.title.to_lowercase());
    entries
}

pub fn discover_entry(path: PathBuf) -> Option<Entry> {
    // A previous import can remain in the scan as an unavailable item. A new
    // picker reply must still exist; do not turn an obsolete reply into a save.
    if !crate::catalog_selection::selection_exists(&path) {
        return None;
    }
    let mut entry = Entry::from_path(path)?;
    entry.index("");
    Some(entry)
}

#[derive(Clone)]
pub struct Collection {
    pub id: String,
    pub name: String,
    pub category: String,
}

#[derive(Clone)]
pub struct Library {
    observed: crate::catalog_store::Observed,
    pub categories: Vec<String>,
    pub added: Vec<PathBuf>,
    added_dirs: BTreeSet<PathBuf>,
    pub assignments: BTreeMap<String, String>,
    pub aliases: BTreeMap<String, String>,
    pub excluded: BTreeSet<String>,
    pub order: Vec<String>,
    pub collections: Vec<Collection>,
    pub locations: BTreeMap<String, String>,
}

impl Default for Library {
    fn default() -> Self {
        Self {
            observed: Default::default(),
            categories: DEFAULT_CATEGORIES
                .iter()
                .map(|title| (*title).into())
                .collect(),
            added: Vec::new(),
            added_dirs: BTreeSet::new(),
            assignments: BTreeMap::new(),
            aliases: BTreeMap::new(),
            excluded: BTreeSet::new(),
            order: Vec::new(),
            collections: Vec::new(),
            locations: BTreeMap::new(),
        }
    }
}

impl Library {
    pub fn load(root: &Path) -> Result<Self> {
        let (observed, document) = crate::catalog_store::Observed::load(root)?;
        let Some(data) = document else {
            return Ok(Self::default());
        };
        let pairs = |key: &str| {
            data[key]
                .as_object()
                .into_iter()
                .flatten()
                .take(LIMIT)
                .filter_map(|(key, value)| Some((key.clone(), value.as_str()?.into())))
                .collect()
        };
        let strings = |key: &str| {
            data[key]
                .as_array()
                .into_iter()
                .flatten()
                .take(LIMIT)
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect::<Vec<_>>()
        };
        let mut seen = BTreeSet::new();
        let mut categories: Vec<_> = strings("categories")
            .into_iter()
            .filter(|name| !name.is_empty() && name.chars().count() <= 80)
            .filter(|name| seen.insert(name.clone()))
            .take(24)
            .collect();
        if !categories.iter().any(|name| name == "未分类") {
            categories.truncate(23);
            categories.insert(0, "未分类".into());
        }
        let mut folder_ids = BTreeSet::new();
        let collections = data["collections"]
            .as_array()
            .into_iter()
            .flatten()
            .take(96)
            .filter_map(|folder| {
                let id = folder["id"].as_str()?;
                let name = folder["name"].as_str()?;
                let category = folder["category"].as_str()?;
                (id.len() == 23
                    && id.starts_with("folder:")
                    && id[7..].chars().all(|ch| ch.is_ascii_hexdigit())
                    && !name.trim().is_empty()
                    && name.chars().count() <= 80
                    && categories.iter().any(|saved| saved == category)
                    && folder_ids.insert(id.to_owned()))
                .then(|| Collection {
                    id: id.into(),
                    name: name.into(),
                    category: category.into(),
                })
            })
            .collect();
        let mut locations: BTreeMap<String, String> = pairs("locations");
        locations
            .retain(|entry, folder| !entry.starts_with("folder:") && folder_ids.contains(folder));
        Ok(Self {
            observed,
            categories,
            added: strings("added")
                .into_iter()
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
                .collect(),
            added_dirs: strings("addedDirectories")
                .into_iter()
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
                .collect(),
            assignments: pairs("assignments"),
            aliases: pairs("aliases"),
            excluded: strings("excluded").into_iter().collect(),
            order: strings("order"),
            collections,
            locations,
        })
    }

    pub fn reload_changed(&mut self, root: &Path) -> Result<bool> {
        let current = Self::load(root)?;
        if self.observed == current.observed {
            return Ok(false);
        }
        *self = current;
        Ok(true)
    }

    pub fn save(&mut self, root: &Path) -> Result<()> {
        self.observed.save(root, json!({
                "schema":1, "categories":self.categories, "added":self.added,
                "addedDirectories":self.added.iter().filter(|path| self.added_dirs.contains(*path)).collect::<Vec<_>>(),
                "assignments":self.assignments, "aliases":self.aliases, "excluded":self.excluded, "order":self.order,
                "locations":self.locations,
                "collections":self.collections.iter().map(|folder| json!({"id":folder.id,"name":folder.name,"category":folder.category})).collect::<Vec<_>>(),
            }),
        )
    }

    /// Apply only an actual picker selection. A conflicting repair may not
    /// overwrite another entry's alias, folder, category or order.
    pub fn apply_pick(
        &mut self,
        entries: &[Entry],
        old: Option<&Entry>,
        entry: &Entry,
    ) -> Result<()> {
        if let Some(old) = old {
            crate::catalog_selection::validate_repair(
                &old.id,
                &entry.id,
                entries.iter().map(|e| e.id.as_str()),
            )?;
            self.excluded.insert(old.id.clone());
            self.forget_path(&old.path);
            for map in [
                &mut self.aliases,
                &mut self.assignments,
                &mut self.locations,
            ] {
                if let Some(value) = map.remove(&old.id) {
                    map.insert(entry.id.clone(), value);
                }
            }
            for key in self.order.iter_mut().filter(|key| **key == old.id) {
                key.clone_from(&entry.id);
            }
        }
        if !self.added.contains(&entry.path) {
            self.added.push(entry.path.clone());
        }
        if entry.kind == Kind::Directory {
            self.added_dirs.insert(entry.path.clone());
        } else {
            self.added_dirs.remove(&entry.path);
        }
        self.excluded.remove(&entry.id);
        Ok(())
    }

    pub fn forget_path(&mut self, path: &Path) {
        self.added.retain(|saved| saved != path);
        self.added_dirs.remove(path);
    }

    pub fn category(&self, entry: &Entry) -> &str {
        if let Some(folder) = self
            .collection(&entry.id)
            .or_else(|| self.parent(&entry.id))
        {
            return &folder.category;
        }
        self.assignments
            .get(&entry.id)
            .filter(|name| self.categories.contains(name))
            .map_or("未分类", String::as_str)
    }

    pub fn collection(&self, id: &str) -> Option<&Collection> {
        self.collections.iter().find(|folder| folder.id == id)
    }

    pub fn parent(&self, id: &str) -> Option<&Collection> {
        self.locations.get(id).and_then(|id| self.collection(id))
    }

    pub fn create_collection(&mut self, name: String, category: String) -> Result<String> {
        if self.collections.len() >= 96 || !self.categories.contains(&category) {
            return Err("此分类目前不能新增收纳文件夹。".into());
        }
        let id = (0..=self.collections.len())
            .map(|salt| {
                format!(
                    "folder:{:016x}",
                    stable_key(&format!("{category}\n{name}\n{salt}"))
                )
            })
            .find(|id| self.collection(id).is_none())
            .ok_or("无法分配收纳文件夹编号。")?;
        self.collections.push(Collection {
            id: id.clone(),
            name,
            category,
        });
        Ok(id)
    }

    pub fn move_entry(&mut self, id: &str, category: String, folder: Option<&str>) {
        if let Some(collection) = self.collections.iter_mut().find(|item| item.id == id) {
            collection.category = category;
        } else {
            self.assignments.insert(id.to_owned(), category);
            if let Some(folder) = folder {
                self.locations.insert(id.to_owned(), folder.to_owned());
            } else {
                self.locations.remove(id);
            }
        }
    }

    pub fn dissolve(&mut self, id: &str) {
        if let Some(index) = self.collections.iter().position(|folder| folder.id == id) {
            let folder = self.collections.remove(index);
            self.locations.retain(|entry, saved| {
                if saved != id {
                    return true;
                }
                self.assignments
                    .insert(entry.clone(), folder.category.clone());
                false
            });
            self.order.retain(|saved| saved != id);
        }
    }

    pub fn prepare(&self, entries: &mut Vec<Entry>) {
        entries.retain(|entry| entry.kind != Kind::Collection);
        entries.extend(self.collections.iter().map(Entry::collection));
        for entry in entries.iter_mut() {
            // Do not guess the kind of untyped historical entries. A folder
            // explicitly picked by the user retains the correct repair picker.
            if !entry.available
                && self.added_dirs.contains(&entry.path)
                && self.added.contains(&entry.path)
            {
                entry.kind = Kind::Directory;
                if let Some(name) = crate::catalog_selection::item_title(&entry.path, true) {
                    entry.title = name;
                }
                entry.index("");
            }
            if let Some(alias) = self.aliases.get(&entry.id) {
                entry.index(alias);
            }
        }
        if !self.order.is_empty() {
            let order: BTreeMap<_, _> = self
                .order
                .iter()
                .enumerate()
                .map(|(index, id)| (id, index))
                .collect();
            entries.sort_by_key(|entry| order.get(&entry.id).copied().unwrap_or(usize::MAX));
        }
    }
}

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}

struct Pidl(*mut Common::ITEMIDLIST);
impl Drop for Pidl {
    fn drop(&mut self) {
        unsafe {
            CoTaskMemFree(Some(self.0.cast()));
        }
    }
}
fn parse_id(path: &Path) -> Result<Pidl> {
    let name = wide(path);
    let mut id = std::ptr::null_mut();
    unsafe {
        SHParseDisplayName(PCWSTR(name.as_ptr()), None::<&IBindCtx>, &mut id, 0, None)?;
    }
    if id.is_null() {
        return Err("Windows 未返回此项目。".into());
    }
    Ok(Pidl(id))
}

pub struct Icon(usize);
impl Icon {
    pub fn handle(&self) -> HICON {
        HICON(self.0 as _)
    }

    pub fn load(entry: &Entry) -> Option<Self> {
        if !entry.available || entry.kind == Kind::Action {
            return None;
        }
        if entry.kind != Kind::Packaged {
            return crate::graphics::shell_hicon(&entry.path).map(|icon| Self(icon.0 as usize));
        }
        let id = parse_id(&entry.path).ok()?;
        unsafe {
            let mut file = SHFILEINFOW::default();
            let pidl = PCWSTR(id.0.cast());
            if SHGetFileInfoW(
                pidl,
                FILE_FLAGS_AND_ATTRIBUTES(0),
                Some(&mut file),
                size_of::<SHFILEINFOW>() as u32,
                SHGFI_PIDL | SHGFI_SYSICONINDEX,
            ) != 0
            {
                if let Ok(list) = SHGetImageList::<IImageList>(SHIL_EXTRALARGE as i32) {
                    if let Ok(image) = list.GetIcon(file.iIcon, ILD_TRANSPARENT.0) {
                        return Some(Self(image.0 as usize));
                    }
                }
            }
            if SHGetFileInfoW(
                pidl,
                FILE_FLAGS_AND_ATTRIBUTES(0),
                Some(&mut file),
                size_of::<SHFILEINFOW>() as u32,
                SHGFI_PIDL | SHGFI_ICON,
            ) != 0
                && !file.hIcon.is_invalid()
            {
                Some(Self(file.hIcon.0 as usize))
            } else {
                None
            }
        }
    }
}
impl Drop for Icon {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyIcon(self.handle());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_scans_only_injected_sources_and_repairs_without_losing_other_records() {
        let root = tempfile::tempdir().unwrap();
        let desk = root.path().join("synthetic-desktop");
        let menu = root.path().join("synthetic-menu");
        let state = root.path().join("empty-state");
        let dotted = desk.join("作品.v2");
        let nested = menu.join("group");
        for dir in [&dotted, &nested, &state] {
            fs::create_dir_all(dir).unwrap();
        }
        let desktop_app = desk.join("Demo.exe");
        let menu_app = nested.join("Demo.exe");
        let ignored = nested.join("not-on-menu.txt");
        let imported = root.path().join("user-selected.txt");
        let wrong = root.path().join("missing.txt");
        for file in [
            &desktop_app,
            &menu_app,
            &ignored,
            &imported,
            &desk.join("desktop.ini"),
        ] {
            fs::write(file, b"fixture; not executable").unwrap();
        }
        let discover = |added: &[PathBuf]| {
            discover_sources(added, [(menu.clone(), true), (desk.clone(), false)], || {
                vec![Entry::packaged("Fixture!App", "Fixture Store".into())]
            })
        };
        let entries = discover(std::slice::from_ref(&imported));
        assert_eq!(entries.iter().filter(|e| e.title == "Demo").count(), 2);
        assert!(
            !entries
                .iter()
                .any(|e| e.path == ignored || e.path == desk.join("desktop.ini"))
        );
        assert!(
            entries
                .iter()
                .any(|e| e.kind == Kind::Packaged && e.title == "Fixture Store")
        );
        assert!(
            entries
                .iter()
                .any(|e| e.kind == Kind::Directory && e.title == "作品.v2")
        );
        assert!(
            entries
                .iter()
                .any(|e| e.kind == Kind::File && e.path == imported && e.available)
        );
        assert!(discover_entry(wrong.clone()).is_none());
        let previous = discover_entry(imported.clone()).unwrap();
        let occupied = discover_entry(menu_app).unwrap();
        let mut lib = Library::default();
        lib.apply_pick(&entries, None, &previous).unwrap();
        lib.aliases.insert(previous.id.clone(), "keep old".into());
        lib.aliases.insert(occupied.id.clone(), "keep other".into());
        lib.order = vec![previous.id.clone(), occupied.id.clone()];
        lib.save(&state).unwrap();
        let bytes = fs::read(state.join(FILE)).unwrap();
        assert!(
            lib.apply_pick(&entries, Some(&previous), &occupied)
                .is_err()
        );
        lib.save(&state).unwrap();
        assert_eq!(
            fs::read(state.join(FILE)).unwrap(),
            bytes,
            "rejected repair altered state"
        );
        fs::rename(&imported, &wrong).unwrap();
        assert!(
            discover_entry(imported.clone()).is_none(),
            "stale picker target was accepted"
        );
        let mut lib = Library::load(&state).unwrap();
        let catalog = discover(&lib.added);
        let vanished = catalog
            .iter()
            .find(|entry| entry.path == imported)
            .expect("a vanished historical import must remain visible in the catalog");
        assert!(!vanished.available, "the vanished import must not be launched");
        assert_eq!(
            vanished.id, previous.id,
            "a vanished historical import must keep its ID when reopened and repaired"
        );
        let replacement = discover_entry(wrong.clone()).unwrap();
        lib.apply_pick(&catalog, Some(vanished), &replacement)
            .unwrap();
        lib.save(&state).unwrap();
        let reopened = Library::load(&state).unwrap();
        assert_eq!(reopened.added, [wrong.clone()]);
        assert_eq!(
            reopened.order,
            [replacement.id.clone(), occupied.id.clone()]
        );
        assert_eq!(reopened.aliases[&occupied.id], "keep other");
        assert_eq!(reopened.aliases[&replacement.id], "keep old");
        assert!(reopened.excluded.contains(&previous.id));
        assert!(!reopened.excluded.contains(&replacement.id));
        assert_eq!(fs::read(wrong).unwrap(), b"fixture; not executable");
        let chosen = discover_entry(dotted.clone()).unwrap();
        let mut lib = reopened;
        lib.apply_pick(&entries, None, &chosen).unwrap();
        lib.save(&state).unwrap();
        fs::remove_dir(&dotted).unwrap();
        let reopened = Library::load(&state).unwrap();
        let mut indexed = discover(&reopened.added);
        reopened.prepare(&mut indexed);
        let missing = indexed.iter().find(|e| e.id == chosen.id).unwrap();
        assert!(!missing.available && missing.kind == Kind::Directory);
        assert_eq!(missing.title, "作品.v2");
        assert!(missing.rank("v2").is_some());
    }

    #[test]
    fn two_catalog_owners_must_reload_before_reapplying_an_edit() {
        let root = tempfile::tempdir().unwrap();
        let mut first = Library::load(root.path()).unwrap();
        let mut second = Library::load(root.path()).unwrap();
        first.aliases.insert("app:a".into(), "first".into());
        first.save(root.path()).unwrap();
        second.aliases.insert("app:b".into(), "second".into());
        assert!(second.save(root.path()).is_err());
        assert!(second.reload_changed(root.path()).unwrap());
        assert_eq!(second.aliases["app:a"], "first");
        assert!(!second.aliases.contains_key("app:b"));
        second.aliases.insert("app:b".into(), "second".into());
        second.save(root.path()).unwrap();
        assert!(first.reload_changed(root.path()).unwrap());
        assert_eq!(first.aliases["app:a"], "first");
        assert_eq!(first.aliases["app:b"], "second");
        assert!(!first.reload_changed(root.path()).unwrap());
    }

    #[test]
    fn matches_original_chinese_index_and_pwa_identity_without_altering_launch() {
        let mut app = Entry::from_path(PathBuf::from(r"C:\fixture\网易云音乐.lnk")).unwrap();
        app.index("cloud music");
        for query in ["网易云", "wangyiyunyinyue", "wyyyl", "cloud", "yun yinyue"] {
            assert!(app.rank(query).is_some(), "{query}");
        }
        assert!(app.rank("calculator").is_none());
        let chrome = Path::new(r"C:\Browser\chrome.exe");
        let first = r#"--profile-directory="Profile 1" --app-id=aa"#;
        assert_eq!(
            identity(
                chrome,
                &format!("--source-shortcut-location=desktop {first}")
            ),
            identity(chrome, first)
        );
        assert_ne!(
            identity(chrome, first),
            identity(chrome, r#"--profile-directory="Profile 2" --app-id=aa"#)
        );
        assert_ne!(
            identity(chrome, first),
            identity(chrome, r#"--profile-directory="Profile 1" --app-id=bb"#)
        );
        assert_ne!(
            identity(chrome, first),
            identity(chrome, &format!("--other {first}"))
        );
    }
}
