use tauri::WebviewWindow;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StackCommandAuth {
    AllowedCallers {
        command: &'static str,
        callers: &'static [&'static str],
    },
    TerminalSessionTarget {
        command: &'static str,
        callers: &'static [&'static str],
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CallerAuthError {
    Unauthorized {
        command: &'static str,
        caller: String,
    },
}

impl From<CallerAuthError> for crate::ipc::IpcError {
    fn from(error: CallerAuthError) -> Self {
        crate::ipc::IpcError::unauthorized(error.into_string())
    }
}

impl From<CallerAuthError> for String {
    fn from(error: CallerAuthError) -> Self {
        error.into_string()
    }
}

impl CallerAuthError {
    pub(crate) fn into_string(self) -> String {
        match self {
            Self::Unauthorized { command, caller } => {
                let _ = caller;
                format!("Unauthorized caller for command {command}")
            }
        }
    }
}

#[cfg(test)]
pub(crate) fn allowed_stack_command_callers(auth: StackCommandAuth) -> &'static [&'static str] {
    match auth {
        StackCommandAuth::AllowedCallers { callers, .. }
        | StackCommandAuth::TerminalSessionTarget { callers, .. } => callers,
    }
}

pub(crate) fn authorize_stack_command(
    window: &WebviewWindow,
    auth: StackCommandAuth,
) -> Result<(), CallerAuthError> {
    authorize_stack_command_caller(window.label(), auth)
}

pub(crate) fn authorize_stack_command_caller(
    caller: &str,
    auth: StackCommandAuth,
) -> Result<(), CallerAuthError> {
    let command = match auth {
        StackCommandAuth::AllowedCallers { command, callers }
        | StackCommandAuth::TerminalSessionTarget { command, callers } => {
            if callers.iter().any(|label| *label == caller) {
                return Ok(());
            }
            command
        }
    };

    Err(CallerAuthError::Unauthorized {
        command,
        caller: caller.to_string(),
    })
}

// terminal session target auth: caller must match stored session target; never trust request target alone.
