use std::fmt::Display;

pub const LOCALE: &str = "en";

pub const FIND_INSTANCE: &str = "Find an instance";
pub const CLEAR_SEARCH: &str = "Clear the search";
pub fn found(shown: usize, all: usize) -> String {
    format!("{shown} of {all}")
}
pub fn none_found(text: &str) -> String {
    format!("No instance matches “{text}”")
}
pub const NONE_FOUND_HINT: &str = "Try a name, a version, a loader or an account.";
pub const LIBRARY_COLUMNS: [&str; 8] = [
    "",
    "Name",
    "Version",
    "Loader",
    "Account",
    "Last played",
    "Total",
    "",
];
pub fn open_instance(name: &str, version: &str, loader: &str) -> String {
    format!("Open {name}, {version}, {loader}")
}
pub const VANILLA: &str = "Vanilla";
pub const NAME_EXAMPLE: &str = "e.g. Survival";
pub const NICKNAME: &str = "Your nickname";
pub const PREPARING_FILES: &str = "Preparing files…";
pub const SETUP_INTERRUPTED: &str = "Setup was interrupted.";
pub const GAME_CLOSED: &str = "Game closed";
pub const VANILLA_HINT: &str = "Vanilla";
pub const CHOOSE_VERSION: &str = "Choose Minecraft version";
pub const PLAN: &str = "Installation plan";
pub const PACK_LOADER: &str = "NeoForge 21.1.172";
pub const PACK_MOD: &str = "Waystones 21.1.15";
pub const PACK_DEPENDENCY: &str = "Requires Balm 21.0.44 (selected)";
pub const PACK_ORIGIN: &str = "CurseForge via Curse Maven. Play installs this pack.";
pub const FIRST_INSTANCE: &str = "Your first instance";
pub const NEW_INSTANCE: &str = "New instance";
pub const NEW_INSTANCE_HINT: &str = "Any version of Minecraft";
pub const CREATE_AN_INSTANCE: &str = "Create an instance";
pub const CREATE_AN_INSTANCE_HINT: &str = "Each instance keeps its own version, mods and worlds.";
pub const ADD_YOUR_ACCOUNT: &str = "Add your account";
pub const ADD_YOUR_ACCOUNT_HINT: &str = "Play with a nickname, without signing in.";
pub const NICKNAME_LABEL: &str = "Nickname";
pub const CREATE_ACCOUNT: &str = "Create account";
pub const SWITCH_VANILLA: &str = "Switch to Vanilla";
pub const USE_PACK: &str = "Use NeoForge + Waystones";
pub const PACK_DEFAULT_NAME: &str = "Waystones 1.21.1";
pub const INSTANCE_NAME: &str = "Instance name";
pub const NAME: &str = "Name";
pub const ACCOUNT: &str = "Account";
pub const ACCOUNTS: &str = "Accounts";
pub const ACCOUNTS_HINT: &str =
    "Local profiles, without signing in. The nickname decides which player you are in a world.";
pub const FIRST_ACCOUNT: &str = "Add a local profile to play.";
pub const ADD_ACCOUNT: &str = "Add account";
pub fn default_account(name: &str) -> String {
    format!("{name}  ·  default")
}
pub const MANAGE_ACCOUNTS: &str = "Manage accounts";
pub const DEFAULT: &str = "Default";
pub fn account_added(name: impl Display) -> String {
    format!("{name} added")
}
pub const MAKE_DEFAULT: &str = "Make default";
pub const RENAME: &str = "Rename";
pub const REMOVE: &str = "Remove";
pub const NOT_USED: &str = "Not used by any instance";
pub fn follows_default(player: impl Display) -> String {
    format!("Default · {player}")
}
pub fn used_by(names: &str) -> String {
    format!("Used by {names}")
}
pub fn new_player(player: impl Display) -> String {
    format!("Existing worlds will treat {player} as a new player.")
}
pub fn rename_title(player: impl Display) -> String {
    format!("Rename {player}?")
}
pub fn remove_title(player: impl Display) -> String {
    format!("Remove {player}?")
}
pub fn default_title(player: impl Display) -> String {
    format!("Make {player} the default?")
}
pub fn rename_warning(names: &str) -> String {
    format!(
        "This changes the player in {names}. Existing worlds will treat the new nickname as a new player, without the old inventory and position."
    )
}
pub fn change_warning(names: &str, player: impl Display) -> String {
    format!(
        "{names} will play as {player}. Existing worlds will treat it as a different player, with its own inventory and position."
    )
}
pub const SETTINGS: &str = "Settings";
pub const SETTINGS_HINT: &str =
    "Defaults for the instances that follow them. A change applies from the next Play.";
pub const MEMORY: &str = "Memory";
pub const MIN_MEMORY: &str = "Minimum (MB)";
pub const MAX_MEMORY: &str = "Maximum (MB)";
pub const JAVA_DECIDES: &str = "Java decides";
pub const JVM_OPTIONS: &str = "JVM options";
pub const JVM_OPTIONS_HINT: &str =
    "Separate options with spaces. Put double quotes around one that contains a space.";
pub const NO_JVM_OPTIONS: &str = "None";
pub const FOLLOWS_DEFAULT: &str = "Follows the default";
pub const OWN_VALUES: &str = "Own values";
pub const ONLY_HERE: &str = "Only for this instance";
pub const FROM_SETTINGS: &str = "From Settings";
pub fn from_settings(value: impl Display) -> String {
    format!("{value}, from Settings")
}
pub fn only_here(value: impl Display) -> String {
    format!("{value}, only for this instance")
}
pub fn megabytes(min: Option<u32>, max: u32) -> String {
    match min {
        Some(min) => format!("{min} to {max} MB"),
        None => format!("{max} MB"),
    }
}
pub fn memory(min: Option<u32>, max: u32) -> String {
    match min {
        Some(min) => format!("Minimum {min} MB  ·  Maximum {max} MB"),
        None => format!("Maximum {max} MB  ·  Java decides the minimum"),
    }
}
pub fn above_pc_memory(total: impl Display) -> String {
    format!(
        "This is more than the {total} MB of memory in this PC. The game can become slow or fail to open."
    )
}
pub fn memory_replaced(options: &str) -> String {
    format!("The JVM options set {options}, which wins over these values.")
}
pub fn option_memory(option: &str) -> String {
    format!("{option} wins over the Memory section.")
}
pub fn option_start(option: &str) -> String {
    format!("{option} replaces the files or the class that start Minecraft.")
}
pub fn option_property(option: &str) -> String {
    format!("{option} replaces a value that the launcher sets.")
}
pub fn option_file(option: &str) -> String {
    format!("{option} brings options from a file, which the launcher does not read.")
}
pub fn option_exit(option: &str) -> String {
    format!("{option} makes Java close without opening the game.")
}
pub const JAVA: &str = "Java";
pub const MINECRAFT: &str = "Minecraft";
pub const MODS: &str = "Mods";
pub const OPEN: &str = "Open";
pub const JAVA_AUTOMATIC: &str = "Automatic";
pub const JAVA_TEMURIN: &str = "Temurin";
pub const JAVA_LOCAL: &str = "On this PC";
pub const JAVA_AUTOMATIC_HINT: &str = "Downloaded once and shared between instances.";
pub const JAVA_TEMURIN_HINT: &str = "Downloaded once from Eclipse Adoptium, when you play.";
pub const JAVA_LOCAL_HINT: &str = "Saving runs this file once to read its version.";
pub const JAVA_PATH_LABEL: &str = "Path of java.exe";
pub const JAVA_PATH_EXAMPLE: &str = r"e.g. C:\Java\bin\java.exe";
pub const JAVA_BROWSE: &str = "Browse";
pub const JAVA_CHOOSE: &str = "Choose a version";
pub const JAVA_VERSION: &str = "Temurin version";
pub const JAVA_FIND: &str = "Find a version";
pub const JAVA_OTHERS: &str = "Other versions";
pub const JAVA_NONE: &str = "No version matches.";
pub fn java_for(minecraft: &str) -> String {
    format!("For Minecraft {minecraft}")
}
pub fn java_version(version: &str) -> String {
    format!("Java {version}")
}
pub const JAVA_LOADING: &str = "Loading Java versions…";
pub const JAVA_NOT_CHOSEN: &str = "Choose a Temurin version, or use Automatic.";
pub const JAVA_PATH: &str = "Enter the full path of a java.exe on this PC.";
pub const JAVA_TITLE: &str = "Play with another Java?";
pub const PLAY_ANYWAY: &str = "Play anyway";
pub fn java_needed(minecraft: &str, major: impl Display) -> String {
    format!("Minecraft {minecraft} asks for Java {major}")
}
pub fn use_java(major: impl Display) -> String {
    format!("Use Java {major}")
}
pub fn automatic_java(name: &str) -> String {
    format!("{name} now uses the automatic Java")
}
pub fn java_mismatch(needed: impl Display, found: impl Display) -> String {
    format!("Minecraft asks for Java {needed}, but this instance uses Java {found}.")
}
pub fn java_note(needed: impl Display, found: impl Display) -> String {
    format!(
        "{} Play asks before opening it.",
        java_mismatch(needed, found)
    )
}
pub fn java_question(name: &str, needed: impl Display, found: impl Display) -> String {
    format!(
        "{name} uses Java {found}, but Minecraft asks for Java {needed}. The game may not open or may close while you play. Your answer is kept until the Java or the Minecraft version changes."
    )
}
pub const MEMORY_TITLE: &str = "Memory may run short";
/// `other` is the name of the active instance, when there is only one.
pub fn memory_question(name: &str, other: Option<&str>, crowd: &crate::jvm::Crowd) -> String {
    let gb = |mib: u32| format!("{} GB", (f64::from(mib) / 102.4).round() / 10.);
    let with = match other {
        Some(other) => other.to_string(),
        None => format!("the {} instances", crowd.active),
    };
    format!(
        "{name} can use up to {}. With {with} already active, that makes {}, and this PC has {}. The games can slow down or close. Play anyway is remembered until the launcher closes.",
        gb(crowd.new_mib),
        gb(crowd.all_mib),
        gb(crowd.pc_mib),
    )
}
pub const CANCEL: &str = "Cancel";
pub const PAUSE: &str = "Pause";
pub const RESUME: &str = "Resume";
pub const SAVE: &str = "Save changes";
pub const DISCARD: &str = "Discard";
pub const UNSAVED_TITLE: &str = "Save your changes?";
pub fn unsaved_text(name: impl Display) -> String {
    format!("{name} has changes that are not saved.")
}
pub const UNSAVED_SETTINGS: &str = "The settings have changes that are not saved.";
pub const SAVE_NOW: &str = "Save";
pub const SETTINGS_SAVED: &str = "Changes saved";
pub fn now(value: impl Display) -> String {
    format!("Now  ·  {value}")
}
/// Beside what was typed, after someone else changed it.
pub fn changed_to(value: impl Display) -> String {
    format!("Now {value}")
}
pub const SAVE_TO_PLAY: &str = "Save or discard your changes to play";
pub const NICKNAME_HINT: &str = "3–16 characters (A–Z, a–z, 0–9, _)";
pub const CONFIRM_PACK: &str = "Confirm pack";
pub const CREATE: &str = "Create instance";
pub const CLOSE_TITLE: &str = "Close the launcher?";
pub const CLOSE_WORK: &str = "The work can finish in background. The launcher leaves when it ends.";
pub const PAUSED_RESUMES: &str = "What is paused resumes in background.";
pub const STOPPING: &str = "Stopping at a safe point";
pub const CANCELING_HINT: &str = "The window closes when everything stops safely.";
pub const OTHER_TASKS: &str = "Other tasks";
pub fn close_with_games(games: usize, other: bool) -> &'static str {
    match (games > 1, other) {
        (false, false) => "The game stays open. The launcher leaves after it closes.",
        (true, false) => "The games stay open. The launcher leaves after the last one closes.",
        (false, true) => {
            "The game stays open either way. The other tasks can finish in background."
        }
        (true, true) => "The games stay open either way. The other tasks can finish in background.",
    }
}
pub const KEEP_WORKING: &str = "Keep working in background";
pub const KEEP_RUNNING: &str = "Keep running in background";
pub const CANCEL_AND_CLOSE: &str = "Cancel and close";
pub const CANCEL_OTHER_AND_CLOSE: &str = "Cancel other work and close";
pub const GO_BACK: &str = "Go back";
pub const CANCELING: &str = "Canceling…";
pub const CLOSING: &str = "The launcher is closing.";
pub fn progress(label: &str, n: usize, total: usize) -> String {
    if total == 0 {
        return label.into();
    }
    format!("{label}   ·   {n} of {total}")
}
pub fn instance_heading(config: impl Display) -> String {
    format!("Minecraft Java  ·  {config}")
}

pub const IN_GAME: &str = "In game";
pub const NEVER_PLAYED: &str = "No play recorded yet";
/// In seconds. A date in the future counts as now, and a month as 30 days.
pub fn ago(seconds: i64) -> String {
    const DAY: i64 = 86400;
    let count = |n: i64, unit: &str| match n {
        1 => format!("1 {unit} ago"),
        _ => format!("{n} {unit}s ago"),
    };
    match (seconds, seconds / DAY) {
        (..60, _) => "just now".into(),
        (..3600, _) => count(seconds / 60, "minute"),
        (_, 0) => count(seconds / 3600, "hour"),
        (_, days @ ..30) => count(days, "day"),
        (_, days @ ..360) => count(days / 30, "month"),
        (_, days) => count((days / 365).max(1), "year"),
    }
}
pub fn played_ago(ago: &str) -> String {
    format!("Played {ago}")
}
/// With a capital letter at the start.
pub fn sentence(text: &str) -> String {
    let mut chars = text.chars();
    let first = chars.next().map(char::to_uppercase);
    first.into_iter().flatten().chain(chars).collect()
}
pub fn total(total: i64) -> String {
    let (hours, minutes) = (total / 3600, total / 60 % 60);
    match (hours, minutes) {
        (0, 0) => "less than 1 min".into(),
        (0, _) => format!("{minutes} min"),
        (1..10, 1..) => format!("{hours} h {minutes} min"),
        _ => format!("{hours} h"),
    }
}
pub fn in_total(seconds: i64) -> String {
    format!("{} in total", total(seconds))
}
/// `since` and `all` are in seconds.
pub fn played(since: i64, all: i64) -> String {
    format!("{}  ·  {}", played_ago(&ago(since)), in_total(all))
}
pub fn unrecorded(reason: &str) -> String {
    format!("Could not record when this game was closed. {reason}")
}
pub const PREPARING: &str = "Preparing";
pub const DISCOVER: &str = "Discover";
pub const UNSUPPORTED: &str = "Unsupported";
pub const NOT_SUPPORTED: &str = "Not supported by this launcher";
pub const PREPARING_ACTION: &str = "Preparing…";
pub const PLAY: &str = "Play";
pub const LIBRARY: &str = "Library";
pub const INSTANCES: &str = "Instances";
pub const ISLAND: &str = "Island";
pub fn place(place: crate::places::Place) -> &'static str {
    use crate::places::Place;
    match place {
        Place::Workshop => "Workshop",
        Place::Cherry => "Cherry grove",
        Place::Lake => "Lake",
        Place::Nether => "Nether",
        Place::Desert => "Desert oasis",
        Place::Igloo => "Igloo at night",
    }
}
pub const GRID: &str = "Grid view";
pub const LIST: &str = "List view";
pub const LICENSE_NOTICE: &str =
    "First launch downloads about 1 GB. A Minecraft Java license is required.";

pub const SEARCH_MODS: &str = "Search mods by name or keyword";
pub const DISCOVER_MODS: &str = "Discover mods";
pub const ALL_SOURCES: &str = "All sources";
pub const ALL_VERSIONS: &str = "All versions";
pub const ALL_LOADERS: &str = "All loaders";
pub const ALL_CATEGORIES: &str = "All categories";
pub const ADVENTURE: &str = "Adventure";
pub const MAGIC: &str = "Magic";
pub const STORAGE: &str = "Storage";
pub const TECHNOLOGY: &str = "Technology";
pub const RANK: &str = "Source rank";
pub const DOWNLOADS: &str = "Downloads";
pub const RETRY: &str = "Retry";
pub const NO_MODS: &str = "No matches. Try a different keyword or fewer filters.";
pub const PREVIOUS: &str = "Previous";
pub const NEXT: &str = "Next";
pub const SEARCH: &str = "Search";
pub const SEARCHING_MODS: &str = "Searching mods";
pub const ORDER: &str = "Order";
pub const LOADER: &str = "Loader";
pub const CATEGORY: &str = "Category";
pub fn project_origin(author: &str, source: &str, downloads: &str) -> String {
    format!("{author}  ·  {source}  ·  {downloads}")
}
pub fn searching(name: impl Display) -> String {
    format!("Searching {name}…")
}
pub fn page(page: impl Display) -> String {
    format!("Page {page}")
}
pub fn project_count(count: usize) -> String {
    match count {
        1 => "1 project on this page".into(),
        _ => format!("{count} projects on this page"),
    }
}
pub fn download_count(count: u64) -> String {
    match count {
        1 => "1 download".into(),
        _ => format!("{count} downloads"),
    }
}

pub const SEARCH_VERSIONS: &str = "Search by version ID";
pub const CACHED: &str = "Cached catalog";
pub const LOADING_VERSIONS: &str = "Loading Minecraft versions…";
pub const LOAD_CANCELED: &str = "Loading was canceled. Select Refresh to load the versions.";
pub const VERSIONS: &str = "Minecraft versions";
pub const REFRESH: &str = "Refresh";
pub const BACK: &str = "Back";
pub const COMPATIBILITY_HINT: &str =
    "Vanilla · Select a version to check whether this build can open it.";
pub const ALL: &str = "All";
pub const SELECTED: &str = "Selected";
pub const SELECT: &str = "Select";
pub fn checking(id: impl Display) -> String {
    format!("Checking Minecraft {id}…")
}
pub fn version_count(origin: &str, count: usize) -> String {
    match count {
        0 => format!("{origin} · No matches. Try All or a different ID."),
        1 => format!("{origin} · 1 version"),
        _ => format!("{origin} · {count} versions"),
    }
}

pub const RELEASE: &str = "Release";
pub const SNAPSHOT: &str = "Snapshot";
pub const PRE_RELEASE: &str = "Pre-release";
pub const CANDIDATE: &str = "Release candidate";
pub const ALPHA: &str = "Alpha";
pub const BETA: &str = "Beta";
pub const OTHER: &str = "Other";

pub const INVALID_NAME: &str = "Enter an instance name with 1 to 40 characters.";
pub const INVALID_NICKNAME: &str =
    "Enter a nickname with 3 to 16 characters using only A–Z, a–z, 0–9 or _.";

pub const INVALID_IDENTIFIER: &str = "Invalid Minecraft or loader identifier.";
pub const PRESET_REQUIRES: &str =
    "The Waystones preset requires Minecraft 1.21.1 and NeoForge 21.1.172.";
pub const MEMORY_NUMBER: &str = "Enter memory as a whole number of MB, such as 4096.";
pub const MEMORY_MAXIMUM: &str = "The maximum memory must be between 512 and 1048576 MB.";
pub const MEMORY_MINIMUM: &str = "The minimum memory must be at least 1 MB and not above the maximum. Leave it empty to let Java decide.";
pub const MEMORY_NEEDS_MAXIMUM: &str = "Set a maximum memory together with the minimum.";
pub const OPTION_QUOTE: &str = "Close every double quote in the JVM options.";
pub const OPTION_CONTROL: &str =
    "The JVM options contain a tab, a line break or another control character. Remove it.";
pub const OPTION_SPACE: &str = "A JVM option cannot start or end with a space.";
pub const OPTION_LOOSE: &str = "The JVM options contain a word that is not an option, so Java would run it in place of Minecraft. Options start with a dash.";
pub const INVALID_JAVA: &str = "Invalid Java settings.";
pub fn vanilla(version: impl Display) -> String {
    format!("Vanilla {version}")
}
pub fn with_loader(version: impl Display, family: impl Display, build: impl Display) -> String {
    format!("{version} · {family} {build}")
}

pub const LIBRARY_BUSY: &str =
    "Another launcher process is using the library. Wait for it to finish, then reload.";
pub const DUPLICATE_NAME: &str = "An instance with this name already exists.";
pub const INSTANCE_IN_USE: &str =
    "This instance is being prepared or played. Edit or delete it when that ends.";
pub const FOLDER: &str = "Folder";
pub const OPEN_FOLDER: &str = "Open folder";
pub const FOLDER_HINT: &str = "Worlds, screenshots, mods and logs of this instance";
pub const DELETE_INSTANCE: &str = "Delete instance";
pub const DELETE: &str = "Delete";
pub const DELETE_HINT: &str = "Its folder goes to the Recycle Bin, with its worlds";
pub fn delete_title(name: impl Display) -> String {
    format!("Delete {name}?")
}
pub const DELETE_CHECKING: &str = "Checking its worlds…";
pub fn delete_text(contents: crate::library::Contents) -> String {
    let what = match (contents.folder, contents.worlds) {
        (false, _) => return "It has no files yet. Only the instance is removed.".into(),
        (_, 0) => "Its folder goes to the Recycle Bin. It has no worlds.".to_string(),
        (_, 1) => "Its folder goes to the Recycle Bin, with 1 world.".to_string(),
        (_, n) => format!("Its folder goes to the Recycle Bin, with {n} worlds."),
    };
    format!("{what} Accounts and the files shared with other instances stay.")
}
pub const DELETE_UNSAVED: &str = "The changes that are not saved are lost.";
pub const DELETING: &str = "Deleting…";
pub fn deleted(name: impl Display) -> String {
    format!("{name} was deleted.")
}
pub const FOLDER_IN_USE: &str = "Nothing was deleted, because the folder of this instance is in use. Close the game and the programs that use its files, then try again";
pub const NOT_RECYCLED: &str =
    "Nothing was deleted, because the Recycle Bin did not take the folder. It may be too large";
pub const DELETE_UNFINISHED: &str = "The folder is in the Recycle Bin, but the library could not be updated. Restart the launcher to finish";
pub const FOLDER_NOT_OPENED: &str = "Windows could not open the folder.";
pub const NO_ACCOUNT: &str = "Add an account first.";
pub const ACCOUNT_MISSING: &str = "Account not found.";
pub const ACCOUNT_EXISTS: &str = "An account with this nickname already exists.";
pub const ACCOUNT_IS_DEFAULT: &str =
    "This is the default account. Make another one the default first.";
pub const ACCOUNT_IN_USE: &str =
    "This would change an instance that is being prepared or played. Try again when that ends.";
pub const STALE_SETTINGS: &str =
    "The settings changed since you opened them. Review the current values and try again.";
pub const STALE_ACCOUNTS: &str = "The accounts changed meanwhile. Check them and confirm again.";
pub const MIGRATION_CHANGED_PLAYER: &str = "The migration would change a player.";
pub const INSTANCE_MISSING: &str = "Instance not found.";
pub const INSTANCE_CHANGED: &str =
    "This instance changed since you opened it. Reload to see the current values.";
pub const INSTANCE_GONE: &str = "This instance no longer exists.";
pub const CANNOT_PLAY: &str = "This launcher cannot play this instance";
pub const CANNOT_PLAY_TEXT: &str =
    "Its configuration is not supported in this version. The files and worlds are kept.";
pub const STALE_INSTANCE: &str =
    "This instance changed since you opened it. Review the current version and try again.";
pub const LIBRARY_CLOSED: &str = "The library is not loaded yet.";
pub const REUSED_REQUEST: &str = "This creation request was already used with other details.";
pub const LOADING_LIBRARY: &str = "Loading library…";
pub const LIBRARY_FAILED: &str = "Could not load the library";
pub const LIBRARY_USED: &str = "Another launcher is using the library";
pub const LIBRARY_USED_HINT: &str = "Wait for it to finish, then reload.";
pub const LIBRARY_NEWER: &str = "This library needs a newer launcher";
pub const LIBRARY_NEWER_HINT: &str =
    "It was last opened by a newer version, and this one cannot read it.";
pub fn layout_lost(reason: &str) -> String {
    format!("Could not keep this view for the next start. {reason}")
}
pub const LIBRARY_DAMAGED: &str = "The library file is damaged or is not a launcher library.";
pub const LIBRARY_KEPT: &str =
    "Nothing was deleted. The instances and their worlds are still on this PC.";
pub const OPEN_LIBRARY_FOLDER: &str = "Open library folder";
pub const LIBRARY_FOLDER_MISSING: &str = "The library folder does not exist.";
pub const RELOAD: &str = "Reload";
pub const SAVING: &str = "Saving…";

pub const UNKNOWN_LIBRARY: &str = "Unrecognized library. Expected an empty database.";
pub const INVALID_BACKUP_PATH: &str = "Invalid backup path.";
pub const BACKUP_FAILED: &str =
    "Could not back up the library. Check disk space and folder permissions.";
pub const BACKUP_FINALIZE_FAILED: &str = "Could not finalize the library backup.";
pub const VALIDATION_FAILED: &str = "Library validation failed. Changes were rolled back.";
pub const INVALID_SELECTION: &str = "Invalid instance selection.";
pub const INVALID_ID: &str = "Invalid instance ID.";
pub const INVALID_RUNS: &str = "Invalid record of a game in the library.";
pub fn unsupported_schema(version: impl Display) -> String {
    format!("Unsupported library schema {version}. Use a compatible launcher.")
}
pub fn invalid_whitespace(id: impl Display) -> String {
    format!("Invalid whitespace in instance {id}.")
}
pub fn invalid_account(id: impl Display) -> String {
    format!("Invalid nickname in account {id}.")
}
pub fn no_account_for(id: impl Display) -> String {
    format!("Instance {id} has no account.")
}
pub const INVALID_SETTINGS: &str = "Invalid default settings in the library.";
pub fn invalid_config(id: impl Display) -> String {
    format!("Invalid configuration for instance {id}.")
}

pub const INVALID_RESPONSE: &str = "Unexpected catalog response. Try again later.";
pub const MISSING_KEY: &str = "Set CURSEFORGE_API_KEY and restart to search this catalog.";
pub const DENIED: &str = "Access denied. Check CURSEFORGE_API_KEY.";
pub const RATE_LIMITED: &str = "Rate limited. Wait before retrying.";
pub const UNREACHABLE: &str = "Could not reach the catalog. Check your connection and retry.";

pub const SEARCH_CANCELED: &str = "Search canceled.";
pub const INTERRUPTED: &str = "Search interrupted. Retry.";
pub const SAME_PLAY: &str = "This instance is already being prepared or played.";
pub const MEMORY_SHORT: &str = "Memory may run short with the other instances that are active.";
pub const QUEUE_FULL: &str = "Too many tasks are waiting. Retry in a moment.";
pub const CYCLIC_WORK: &str = "This work depends on itself.";
pub const ACTION_DENIED: &str = "This client is not allowed to run this action.";
pub const MISSING_REQUEST: &str = "This permission request is no longer open.";
pub const OWNER_ACCESS: &str = "The owner's permissions cannot be revoked.";
pub const WINDOW_REQUIRED: &str = "Window required. Show the launcher window first.";
pub const FORM_IN_USE: &str = "This form was started by someone else. Edit the instance directly.";
pub const UNAVAILABLE: &str = "This action is not available right now.";
pub const NOT_LISTED: &str = "This project is not on the current list.";
pub const INVALID_AREA: &str = "The window must fit its minimum size and stay on a screen.";

pub const NO_TASKS: &str = "Nothing is running";
pub const TASKS: &str = "Tasks";
pub const NO_TASKS_HINT: &str = "Preparations and games show here, on every screen.";
pub const WAITING: &str = "Waiting";
pub const FINISHED: &str = "Finished";
pub const CLEAR: &str = "Clear";
pub const DISMISS: &str = "Dismiss";
pub const MOVE_UP: &str = "Move up";
pub const SHOW_FEWER: &str = "Show fewer";
pub const READY: &str = "Ready";
pub const PREPARED: &str = "Prepared";
pub const TASK_RUNNING: &str = "Running";
pub const TASK_PAUSING: &str = "Pausing…";
pub const TASK_PAUSED: &str = "Paused";
pub const TASK_FAILED: &str = "Failed";
pub const TASK_CANCELED: &str = "Canceled";
pub const TASK_INTERRUPTED: &str = "Interrupted. Retry.";
pub const TASK_LOAD_VERSIONS: &str = "Load Minecraft versions";
pub const TASK_LOAD_JAVA: &str = "Load Java versions";
pub fn held(state: &str, progress: &str) -> String {
    format!("{state}   ·   {progress}")
}
/// Games, running, paused, waiting and failed.
pub fn task_summary(counts: [usize; 5]) -> String {
    let names = ["in game", "running", "paused", "waiting", "failed"];
    let shown = counts
        .into_iter()
        .zip(names)
        .filter(|(count, _)| *count > 0);
    let shown: Vec<_> = shown
        .map(|(count, name)| format!("{count} {name}"))
        .collect();
    if shown.is_empty() {
        return NO_TASKS.into();
    }
    shown.join(", ")
}
pub fn tasks_label(summary: &str) -> String {
    format!("Tasks. {summary}")
}
pub fn show_more(count: usize) -> String {
    format!("Show {count} more")
}
pub fn games_open(count: usize) -> String {
    format!("{count} in game")
}
/// A control and what it is for, for screen readers.
pub fn control(action: &str, name: &str) -> String {
    format!("{action}: {name}")
}
pub fn percent(thousandths: u16) -> String {
    format!("{}%", thousandths / 10)
}
/// How long a game is open.
pub fn clock(seconds: u64) -> String {
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    match hours {
        0 => format!("{minutes}:{seconds:02}"),
        _ => format!("{hours}:{minutes:02}:{seconds:02}"),
    }
}
pub fn time((hour, minute): (u16, u16)) -> String {
    format!("{hour:02}:{minute:02}")
}
pub fn task_search(source: impl Display, text: &str, page: usize) -> String {
    let text = if text.is_empty() {
        String::new()
    } else {
        format!("  ·  “{text}”")
    };
    format!("Search {source}{text}  ·  page {page}")
}
pub fn task_check(id: impl Display) -> String {
    format!("Check Minecraft {id}")
}
pub const TASK_LOAD_LIBRARY: &str = "Load library";
pub const TASK_CREATE: &str = "Create instance";
pub fn task_edit(name: impl Display) -> String {
    format!("Save {name}")
}
pub fn task_select(name: impl Display) -> String {
    format!("Select {name}")
}
pub fn task_resolve(name: impl Display) -> String {
    format!("Open {name}")
}
pub fn task_delete(name: impl Display) -> String {
    format!("Delete {name}")
}
pub fn task_contents(name: impl Display) -> String {
    format!("Check the worlds of {name}")
}
pub fn task_folder(name: impl Display) -> String {
    format!("Open the folder of {name}")
}
pub fn task_account_add(name: impl Display) -> String {
    format!("Add account {name}")
}
pub fn task_account_rename(name: impl Display) -> String {
    format!("Rename account to {name}")
}
pub const TASK_ACCOUNT_REMOVE: &str = "Remove account";
pub const TASK_ACCOUNT_DEFAULT: &str = "Change default account";
pub const TASK_SETTINGS: &str = "Save settings";
pub const TASK_LIBRARY_FOLDER: &str = "Open the library folder";
pub const TASK_LAYOUT: &str = "Keep the view of the library";
pub fn unnamed_instance(id: impl Display) -> String {
    format!("instance {id}")
}
pub fn task_prepare(name: impl Display) -> String {
    format!("Prepare {name}")
}
pub fn task_game(name: impl Display) -> String {
    format!("Run {name}")
}

pub const EMPTY_CATALOG: &str = "Empty Minecraft catalog.";
pub const INVALID_ENTRY: &str = "Invalid Minecraft catalog entry.";
pub const CATALOG_FAILED: &str =
    "Could not load the Minecraft catalog. Check your connection and retry.";
pub fn absent_version(id: impl Display) -> String {
    format!("Minecraft {id} is absent from this catalog. Refresh Versions.")
}
pub fn metadata_unavailable(id: impl Display) -> String {
    format!("Minecraft {id} metadata is unavailable.")
}
pub fn invalid_metadata(id: impl Display) -> String {
    format!("Invalid metadata for Minecraft {id}.")
}

pub const SETUP_CANCELED: &str = "Setup canceled.";
pub const OFFLINE_METADATA: &str = "Metadata unavailable offline.";
pub const INVALID_CACHE: &str = "Missing or invalid cached file.";
pub const INVALID_FILE: &str = "The file is incomplete or invalid.";
pub const INSTALLER_FAILED: &str = "The installer failed.";

pub const UNEXPECTED_MODS: &str =
    "Unexpected mods folder. Restore the approved pack before playing.";
pub const PRIVATE_FILE: &str = "Expected a private mod file.";
pub const NEOFORGE_INSTALLER: &str = "NeoForge installer";
pub const NEOFORGE_FAILED: &str = "NeoForge setup failed. See neoforge-21.1.172/installer.log.";
pub const PACK_FILES: &str = "Waystones and Balm";
pub const NEOFORGE_INCOMPLETE: &str = "Incomplete NeoForge installation. Retry Play.";
pub fn missing(path: impl Display) -> String {
    format!("Missing {path}")
}
pub fn unexpected_content(path: impl Display) -> String {
    format!("Unexpected content in {path}.")
}

pub const INVALID_DOWNLOAD: &str = "Invalid Minecraft download.";
pub const REQUIRES_WINDOWS: &str = "This version requires 64-bit Windows on x86-64.";
pub const MINECRAFT_METADATA: &str = "Minecraft metadata";
pub const UNSUPPORTED_ENTRY: &str = "Unsupported Minecraft entry point.";
pub const LEGACY_ARGUMENTS: &str = "Legacy arguments are not supported yet.";
pub const UNSUPPORTED_INDEX: &str = "Unsupported asset index.";
pub const JAVA_METADATA: &str = "Java metadata";
pub const MISSING_LIBRARY: &str = "Missing library download.";
pub const INVALID_FILENAME: &str = "Invalid library filename.";
pub const MINECRAFT_LIBRARIES: &str = "Minecraft and libraries";
pub const ASSET_INDEX: &str = "Asset index";
pub const INVALID_ASSET: &str = "Invalid Minecraft asset.";
pub const ASSETS: &str = "Assets";
pub const UNSUPPORTED_CONFIG: &str = "This instance configuration is not supported in this build.";
pub fn unsupported_metadata(id: impl Display) -> String {
    format!("Unsupported or invalid metadata for Minecraft {id}.")
}
pub fn metadata_mismatch(id: impl Display) -> String {
    format!("Minecraft metadata does not match {id}.")
}
pub fn legacy_java(id: impl Display, major: impl Display) -> String {
    format!(
        "Minecraft {id} needs Java {major} and legacy launch support. Choose a newer version such as 1.21.1."
    )
}
pub fn requires_java(id: impl Display, major: impl Display) -> String {
    format!("Minecraft {id} requires Java {major}, which this build cannot install.")
}
pub fn legacy_natives(id: impl Display, library: impl Display) -> String {
    format!("Minecraft {id} requires legacy native extraction for {library}.")
}
pub fn missing_artifact(library: impl Display) -> String {
    format!("Missing library download for {library}.")
}
pub fn game_exit(status: impl Display, instance: impl Display) -> String {
    format!("Minecraft exited with {status}. See instances/{instance}/launcher.log")
}
pub fn prepare_failed(id: impl Display) -> String {
    format!("Could not prepare Minecraft {id}")
}
pub const JAVA_FAILED: &str = "Could not start Java.";
pub const JAVA_MISSING: &str = "The Java of this instance was not found. Choose another one.";
pub const JAVA_NOT_JAVA: &str = "This file did not answer as Java. Choose another one.";
pub const JAVA_SILENT: &str = "This Java did not answer in 10 seconds. Choose another one.";
pub const JAVA_NOT_64: &str = "This Java is not 64-bit for x86-64. Choose another one.";
pub const JAVA_LIST_FAILED: &str =
    "Could not load the Java versions. Check your connection and retry.";
pub const JAVA_UNAVAILABLE: &str =
    "This Java version could not be found at Eclipse Adoptium. Check your connection and retry.";
pub const JAVA_ARCHIVE: &str = "The downloaded Java is damaged or unexpected. Play tries again.";
pub fn java_label(major: u8) -> &'static str {
    match major {
        17 => "Java 17",
        21 => "Java 21",
        25 => "Java 25",
        _ => "Java",
    }
}
/// Whether a step prepares Java itself.
pub fn is_java(step: &str) -> bool {
    [17, 21, 25, 0].map(java_label).contains(&step)
}

pub const WINDOWS_RULE: &str = "Unsupported Windows version rule.";
pub const UNKNOWN_RULE: &str = "Unknown manifest rule.";
pub const JVM_LAYOUT: &str = "Unsupported JVM argument layout.";
pub const GAME_LAYOUT: &str = "Unsupported Minecraft argument layout.";
