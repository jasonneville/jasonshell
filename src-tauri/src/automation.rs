use crate::shell_action::{ShellAction, ShellActionKind};

pub const LOCAL_AUTOMATION_OPT_IN_FLAG: &str = "--allow-local-automation";
pub const AUTHENTICATED_FLAG: &str = "--authenticated";
pub const USER_PRESENT_FLAG: &str = "--user-present";
pub const CONFIRM_FLAG: &str = "--confirm";

/// Forwarding is live only while the single-instance pipe server is accepting
/// connections; everywhere else (tests, non-Windows, debug multi-instance, pipe
/// creation failure) it is truthfully unavailable.
pub(crate) fn forwarding_status() -> &'static str {
    #[cfg(target_os = "windows")]
    {
        crate::shell_lifecycle::single_instance::forwarding_status()
    }
    #[cfg(not(target_os = "windows"))]
    {
        "unavailable"
    }
}

/// A workspace verb. Workspaces are parsed only so they can be refused with a reason: they are never forwarded
/// and no `ShellActionKind` exists for them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AutomationAction {
    pub kind: AutomationActionKind,
    pub target: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AutomationActionKind {
    ActivateWorkspace,
    DeleteWorkspace,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AutomationSecurityLevel {
    Mutating,
    Destructive,
}

pub fn security_level_of(kind: &AutomationActionKind) -> AutomationSecurityLevel {
    match kind {
        AutomationActionKind::ActivateWorkspace => AutomationSecurityLevel::Mutating,
        AutomationActionKind::DeleteWorkspace => AutomationSecurityLevel::Destructive,
    }
}

fn parse_workspace_action(positional: &[&str]) -> Result<AutomationAction, String> {
    match positional {
        ["workspace", "activate", id] => Ok(AutomationAction {
            kind: AutomationActionKind::ActivateWorkspace,
            target: Some((*id).to_string()),
        }),
        ["workspace", "delete", id] => Ok(AutomationAction {
            kind: AutomationActionKind::DeleteWorkspace,
            target: Some((*id).to_string()),
        }),
        _ => Err("unsupported CLI command".to_string()),
    }
}

/// The flags of one CLI invocation. `--json` is client-side presentation only; the server decision never depends
/// on it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CliFlags {
    pub allow_local_automation: bool,
    pub json: bool,
    pub authenticated: bool,
    pub user_present: bool,
    pub confirm: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CliCommand {
    Help,
    /// A verb of the shared registry (CLI, user-set hotkeys and voice all run these).
    Shell(ShellAction),
    /// `workspace activate|delete <id>`: parsed so it can be refused with a reason, never forwarded.
    Workspace(AutomationAction),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CliInvocation {
    pub command: CliCommand,
    pub flags: CliFlags,
}

/// Strict CLI grammar: flags anywhere, exactly the arguments each verb lists, every target validated here with
/// `ShellAction::new` so a bad id never leaves the client process's argv gate. Error messages never echo input.
pub fn parse_cli_invocation(args: &[String]) -> Result<CliInvocation, String> {
    let mut flags = CliFlags::default();
    let mut help = false;
    let mut positional: Vec<&str> = Vec::new();
    let mut index = 0;
    while index < args.len() {
        let arg = args[index].as_str();
        match arg {
            LOCAL_AUTOMATION_OPT_IN_FLAG => flags.allow_local_automation = true,
            AUTHENTICATED_FLAG => flags.authenticated = true,
            USER_PRESENT_FLAG => flags.user_present = true,
            "--json" => flags.json = true,
            CONFIRM_FLAG => {
                index += 1;
                let Some(value) = args.get(index) else {
                    return Err("--confirm requires a value".to_string());
                };
                flags.confirm = Some(value.trim().to_string());
            }
            "--help" | "-h" => help = true,
            value if value.starts_with('-') => return Err("unsupported CLI flag".to_string()),
            value => positional.push(value),
        }
        index += 1;
    }
    if help {
        return Ok(CliInvocation {
            command: CliCommand::Help,
            flags,
        });
    }
    use ShellActionKind::*;
    let shell = |kind: ShellActionKind, target: Option<&str>| {
        ShellAction::new(kind, target).map(CliCommand::Shell)
    };
    let command = match positional.as_slice() {
        [] => return Err("CLI command is required".to_string()),
        ["status"] => shell(Status, None)?,
        ["quick-commands", "list"] => shell(ListQuickCommands, None)?,
        ["themes", "list"] => shell(ListThemes, None)?,
        ["providers"] | ["providers", "list"] => shell(Providers, None)?,
        ["search"] => shell(ShowSearch, None)?,
        ["search", "query", text] => shell(SearchQuery, Some(text))?,
        ["terminal"] => shell(ToggleTerminal, None)?,
        ["stack"] => shell(ToggleStackBrowser, None)?,
        ["quick-commands"] => shell(ToggleQuickCommands, None)?,
        ["settings"] => shell(ShowSettings, None)?,
        ["process-manager"] => shell(ShowProcessManager, None)?,
        ["snip"] => shell(StartSnip, None)?,
        ["quick-command", "run", id] => shell(RunQuickCommand, Some(id))?,
        ["quick-command", "stop", id] => shell(StopQuickCommand, Some(id))?,
        ["audio", "volume", volume] => shell(SetVolume, Some(volume))?,
        ["audio", "mute", mode] => shell(SetMute, Some(mode))?,
        ["theme", "set", id] => shell(SetTheme, Some(id))?,
        ["window", layout] => shell(SnapWindow, Some(layout))?,
        ["speech", "toggle"] => shell(ToggleSpeech, None)?,
        ["stack", "open", folder] => shell(OpenStack, Some(folder))?,
        ["voice"] => shell(ToggleVoiceCommand, None)?,
        ["workspace", ..] => CliCommand::Workspace(parse_workspace_action(&positional)?),
        _ => return Err("unsupported CLI command".to_string()),
    };
    Ok(CliInvocation { command, flags })
}
