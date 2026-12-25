use crate::editor::{App, EditorError, TabId, VaultTask};
use crate::vault::search::fuzzy_score;
use crate::vault::Date;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandCategory {
    Editor,
    Vault,
}

impl CommandCategory {
    fn title(self) -> &'static str {
        match self {
            Self::Editor => "Editor",
            Self::Vault => "Vault",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandId {
    NewTab,
    OpenFile,
    Save,
    CloseTab,
    Find,
    Replace,
    Undo,
    Redo,
    ToggleWrap,
    ZoomIn,
    ZoomOut,
    OpenRecent,
    Settings,
    OpenVault,
    RebuildIndex,
    DailyNote,
    Graph,
    QuickSwitch,
    FullTextSearch,
    Tasks,
    Cards,
    Board,
}

#[derive(Clone, Copy, Debug)]
pub struct CommandDefinition {
    pub id: CommandId,
    pub title: &'static str,
    pub category: CommandCategory,
    pub keywords: &'static str,
}

pub const COMMAND_DEFINITIONS: &[CommandDefinition] = &[
    CommandDefinition {
        id: CommandId::NewTab,
        title: "New tab",
        category: CommandCategory::Editor,
        keywords: "new empty document ctrl n",
    },
    CommandDefinition {
        id: CommandId::OpenFile,
        title: "Open file…",
        category: CommandCategory::Editor,
        keywords: "open file browse ctrl shift o",
    },
    CommandDefinition {
        id: CommandId::Save,
        title: "Save active tab",
        category: CommandCategory::Editor,
        keywords: "save atomic ctrl s",
    },
    CommandDefinition {
        id: CommandId::CloseTab,
        title: "Close tab",
        category: CommandCategory::Editor,
        keywords: "close tab ctrl w",
    },
    CommandDefinition {
        id: CommandId::Find,
        title: "Find…",
        category: CommandCategory::Editor,
        keywords: "find search text ctrl f f3",
    },
    CommandDefinition {
        id: CommandId::Replace,
        title: "Replace…",
        category: CommandCategory::Editor,
        keywords: "replace find text ctrl h",
    },
    CommandDefinition {
        id: CommandId::Undo,
        title: "Undo",
        category: CommandCategory::Editor,
        keywords: "undo history ctrl z",
    },
    CommandDefinition {
        id: CommandId::Redo,
        title: "Redo",
        category: CommandCategory::Editor,
        keywords: "redo history ctrl y",
    },
    CommandDefinition {
        id: CommandId::ToggleWrap,
        title: "Toggle word wrap",
        category: CommandCategory::Editor,
        keywords: "wrap lines columns",
    },
    CommandDefinition {
        id: CommandId::ZoomIn,
        title: "Zoom in",
        category: CommandCategory::Editor,
        keywords: "larger font zoom",
    },
    CommandDefinition {
        id: CommandId::ZoomOut,
        title: "Zoom out",
        category: CommandCategory::Editor,
        keywords: "smaller font zoom",
    },
    CommandDefinition {
        id: CommandId::OpenRecent,
        title: "Open recent…",
        category: CommandCategory::Editor,
        keywords: "recent files history ctrl r",
    },
    CommandDefinition {
        id: CommandId::Settings,
        title: "Settings…",
        category: CommandCategory::Editor,
        keywords: "font wrap theme syntax colours preferences ctrl comma",
    },
    CommandDefinition {
        id: CommandId::OpenVault,
        title: "Open default vault",
        category: CommandCategory::Vault,
        keywords: "vault notes folder open",
    },
    CommandDefinition {
        id: CommandId::RebuildIndex,
        title: "Rebuild vault index",
        category: CommandCategory::Vault,
        keywords: "vault cache rebuild search index",
    },
    CommandDefinition {
        id: CommandId::DailyNote,
        title: "Open today's daily note",
        category: CommandCategory::Vault,
        keywords: "vault daily today note date",
    },
    CommandDefinition {
        id: CommandId::Graph,
        title: "Show vault graph",
        category: CommandCategory::Vault,
        keywords: "vault graph links nodes ctrl g",
    },
    CommandDefinition {
        id: CommandId::QuickSwitch,
        title: "Vault quick switch…",
        category: CommandCategory::Vault,
        keywords: "vault notes quick switcher ctrl o",
    },
    CommandDefinition {
        id: CommandId::FullTextSearch,
        title: "Search vault full text…",
        category: CommandCategory::Vault,
        keywords: "vault search full text find",
    },
    CommandDefinition {
        id: CommandId::Tasks,
        title: "Tasks",
        category: CommandCategory::Vault,
        keywords: "vault tasks todo checkbox unticked ctrl shift t",
    },
    CommandDefinition {
        id: CommandId::Cards,
        title: "Practise flashcards",
        category: CommandCategory::Vault,
        keywords: "vault cards learn study practice words repeat",
    },
    CommandDefinition {
        id: CommandId::Board,
        title: "Show this note as a board",
        category: CommandCategory::Editor,
        keywords: "board tasks todo doing done cards kanban ctrl shift b",
    },
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaletteMode {
    Commands,
    Recent,
    VaultNotes,
    VaultSearch,
    /// Every unticked checkbox in the vault.
    Tasks,
}

impl PaletteMode {
    pub fn title(self) -> &'static str {
        match self {
            Self::Commands => "Commands",
            Self::Recent => "Open recent",
            Self::VaultNotes => "Vault quick switch",
            Self::VaultSearch => "Vault full-text search",
            Self::Tasks => "Tasks",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PaletteItemId {
    Command(CommandId),
    Recent(usize),
    VaultNote(String),
    Task { rel_path: String, line: usize },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaletteItem {
    pub id: PaletteItemId,
    pub title: String,
    pub subtitle: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaletteOutcome {
    Close,
    ModeChanged,
    /// The window has to do this one: it asks the user something.
    Window(CommandId),
    OpenSettings,
    OpenGraph,
    OpenCards,
    OpenBoard,
}

pub struct CommandPalette {
    mode: PaletteMode,
    query: String,
    selected: usize,
    /// Read once when the page opens, not on every key in the filter.
    tasks: Option<Vec<VaultTask>>,
}

impl Default for CommandPalette {
    fn default() -> Self {
        Self::new()
    }
}

impl CommandPalette {
    pub fn new() -> Self {
        Self {
            mode: PaletteMode::Commands,
            query: String::new(),
            selected: 0,
            tasks: None,
        }
    }

    pub fn mode(&self) -> PaletteMode {
        self.mode
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    pub fn selected_index(&self) -> usize {
        self.selected
    }

    pub fn set_mode(&mut self, mode: PaletteMode) {
        self.mode = mode;
        self.query.clear();
        self.selected = 0;
        self.tasks = None;
    }

    pub fn set_query(&mut self, query: &str) {
        self.query = query.to_string();
        self.selected = 0;
    }

    pub fn move_selection(&mut self, delta: isize, item_count: usize) {
        if item_count == 0 {
            self.selected = 0;
        } else if delta < 0 {
            self.selected = self.selected.saturating_sub(delta.unsigned_abs());
        } else {
            self.selected = self
                .selected
                .saturating_add(delta as usize)
                .min(item_count - 1);
        }
    }

    pub fn items(&mut self, app: &mut App) -> Result<Vec<PaletteItem>, EditorError> {
        match self.mode {
            PaletteMode::Commands => Ok(command_items(&self.query)),
            PaletteMode::Recent => {
                let paths = app.recent_files()?;
                Ok(paths
                    .iter()
                    .enumerate()
                    .filter(|(_, path)| fuzzy_score(&self.query, &path.to_string_lossy()).is_some())
                    .map(|(index, path)| PaletteItem {
                        id: PaletteItemId::Recent(index),
                        title: path
                            .file_name()
                            .map(|name| name.to_string_lossy().into_owned())
                            .unwrap_or_else(|| path.to_string_lossy().into_owned()),
                        subtitle: path.to_string_lossy().into_owned(),
                    })
                    .collect())
            }
            PaletteMode::VaultNotes => {
                let vault = app.vault.as_mut().ok_or_else(no_vault)?;
                vault.refresh_inbox()?;
                Ok(vault
                    .quick_switch(&self.query)
                    .into_iter()
                    .map(|pick| PaletteItem {
                        id: PaletteItemId::VaultNote(pick.rel_path.clone()),
                        title: pick.title,
                        subtitle: pick.rel_path,
                    })
                    .collect())
            }
            PaletteMode::VaultSearch => {
                let vault = app.vault.as_mut().ok_or_else(no_vault)?;
                vault.refresh_inbox()?;
                Ok(vault
                    .search(&self.query)?
                    .into_iter()
                    .map(|hit| PaletteItem {
                        id: PaletteItemId::VaultNote(hit.rel_path.clone()),
                        title: hit.title,
                        subtitle: if hit.snippet.is_empty() {
                            hit.rel_path
                        } else {
                            format!("{} — {}", hit.rel_path, hit.snippet)
                        },
                    })
                    .collect())
            }
            PaletteMode::Tasks => {
                if self.tasks.is_none() {
                    self.tasks = Some(app.vault_tasks()?);
                }
                let query = self.query.to_lowercase();
                let tasks = self.tasks.iter().flatten();
                Ok(tasks
                    .filter(|task| {
                        let searched = format!("{} {}", task.text, task.rel_path);
                        searched.to_lowercase().contains(&query)
                    })
                    .map(|task| PaletteItem {
                        id: PaletteItemId::Task {
                            rel_path: task.rel_path.clone(),
                            line: task.line,
                        },
                        title: task.text.clone(),
                        subtitle: format!("{}, line {}", task.rel_path, task.line),
                    })
                    .collect())
            }
        }
    }

    pub fn execute(
        &mut self,
        app: &mut App,
        item: &PaletteItem,
    ) -> Result<PaletteOutcome, EditorError> {
        match &item.id {
            PaletteItemId::Command(id) => self.execute_command(app, *id),
            PaletteItemId::Recent(index) => {
                app.open_recent(*index)?;
                app.notify(format!("opened recent item {}", index + 1));
                Ok(PaletteOutcome::Close)
            }
            PaletteItemId::VaultNote(rel_path) => {
                app.open_vault_note(rel_path)?;
                app.notify(format!("opened {rel_path}"));
                Ok(PaletteOutcome::Close)
            }
            PaletteItemId::Task { rel_path, line } => {
                let tab = app.open_vault_note(rel_path)?;
                app.goto_line(tab, *line)?;
                app.notify(format!("opened {rel_path}, line {line}"));
                Ok(PaletteOutcome::Close)
            }
        }
    }

    fn execute_command(
        &mut self,
        app: &mut App,
        id: CommandId,
    ) -> Result<PaletteOutcome, EditorError> {
        match id {
            CommandId::NewTab => {
                let tab = app.new_tab();
                app.notify(format!("new tab {tab}"));
                Ok(PaletteOutcome::Close)
            }
            CommandId::OpenFile | CommandId::CloseTab | CommandId::Find | CommandId::Replace => {
                Ok(PaletteOutcome::Window(id))
            }
            CommandId::Save => {
                let tab = active_tab(app)?;
                app.save_tab(tab)?;
                Ok(PaletteOutcome::Close)
            }
            CommandId::Undo => {
                let tab = active_tab(app)?;
                app.undo(tab)?;
                Ok(PaletteOutcome::Close)
            }
            CommandId::Redo => {
                let tab = active_tab(app)?;
                app.redo(tab)?;
                Ok(PaletteOutcome::Close)
            }
            CommandId::ToggleWrap => {
                let tab = active_tab(app)?;
                let current = app.tab(tab)?;
                let wrap = !current.wrap;
                let width = current.wrap_width;
                app.set_wrap(tab, wrap, width)?;
                app.notify(if wrap {
                    "word wrap on"
                } else {
                    "word wrap off"
                });
                Ok(PaletteOutcome::Close)
            }
            CommandId::ZoomIn | CommandId::ZoomOut => {
                let tab = active_tab(app)?;
                let zoom = app.tab(tab)?.zoom;
                let delta = if id == CommandId::ZoomIn { 0.1 } else { -0.1 };
                app.set_zoom(tab, zoom + delta)?;
                Ok(PaletteOutcome::Close)
            }
            CommandId::OpenRecent => {
                self.set_mode(PaletteMode::Recent);
                Ok(PaletteOutcome::ModeChanged)
            }
            CommandId::Settings => Ok(PaletteOutcome::OpenSettings),
            CommandId::OpenVault => {
                ensure_vault(app)?;
                app.notify("opened default vault");
                Ok(PaletteOutcome::Close)
            }
            CommandId::RebuildIndex => {
                ensure_vault(app)?;
                let count = app.vault.as_mut().expect("vault opened").rebuild_index()?;
                app.notify(format!("rebuilt index: {count} notes"));
                Ok(PaletteOutcome::Close)
            }
            CommandId::DailyNote => {
                ensure_vault(app)?;
                let rel_path = app
                    .vault
                    .as_mut()
                    .expect("vault opened")
                    .daily_note(&Date::today())?;
                app.open_vault_note(&rel_path)?;
                Ok(PaletteOutcome::Close)
            }
            CommandId::Graph => {
                ensure_vault(app)?;
                Ok(PaletteOutcome::OpenGraph)
            }
            CommandId::Cards => Ok(PaletteOutcome::OpenCards),
            CommandId::QuickSwitch => {
                ensure_vault(app)?;
                self.set_mode(PaletteMode::VaultNotes);
                Ok(PaletteOutcome::ModeChanged)
            }
            CommandId::FullTextSearch => {
                ensure_vault(app)?;
                self.set_mode(PaletteMode::VaultSearch);
                Ok(PaletteOutcome::ModeChanged)
            }
            CommandId::Board => Ok(PaletteOutcome::OpenBoard),
            CommandId::Tasks => {
                ensure_vault(app)?;
                self.set_mode(PaletteMode::Tasks);
                Ok(PaletteOutcome::ModeChanged)
            }
        }
    }
}

fn command_items(query: &str) -> Vec<PaletteItem> {
    if query.is_empty() {
        return COMMAND_DEFINITIONS.iter().map(definition_item).collect();
    }
    let mut commands = COMMAND_DEFINITIONS
        .iter()
        .filter_map(|definition| {
            let title = fuzzy_score(query, definition.title);
            let keywords = fuzzy_score(query, definition.keywords);
            let score = match (title, keywords) {
                (Some(title), Some(keywords)) => Some(title.max(keywords)),
                (Some(title), None) => Some(title),
                (None, Some(keywords)) => Some(keywords),
                (None, None) => None,
            }?;
            Some((score, definition))
        })
        .collect::<Vec<_>>();
    commands.sort_by(|(left_score, left), (right_score, right)| {
        right_score
            .cmp(left_score)
            .then_with(|| left.title.cmp(right.title))
    });
    commands
        .into_iter()
        .map(|(_, definition)| definition_item(definition))
        .collect()
}

fn definition_item(definition: &CommandDefinition) -> PaletteItem {
    PaletteItem {
        id: PaletteItemId::Command(definition.id),
        title: definition.title.to_string(),
        subtitle: definition.category.title().to_string(),
    }
}

fn active_tab(app: &App) -> Result<TabId, EditorError> {
    app.active_tab_id()
        .ok_or_else(|| EditorError::Message("no active tab".to_string()))
}

fn ensure_vault(app: &mut App) -> Result<(), EditorError> {
    if app.vault.is_none() {
        app.open_default_vault()?;
    }
    Ok(())
}

fn no_vault() -> EditorError {
    EditorError::Message("open a vault before using vault commands".to_string())
}
