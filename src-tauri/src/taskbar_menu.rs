use crate::ipc::blocking::run_blocking;
use crate::ipc::IpcError;
use crate::launchers;
use crate::process_manager;
use crate::shell_windows::{BOTTOM_BAR_LABEL, TOP_BAR_LABEL};
use crate::task_windows::{self, TaskWindowAction};
use base64::engine::general_purpose::URL_SAFE_NO_PAD as BASE64_URL;
use base64::Engine;
use serde::Deserialize;
use tauri::menu::{Menu, MenuEvent, MenuItem};
use tauri::{AppHandle, Emitter, LogicalPosition, Manager, WebviewWindow};

const TASKBAR_REFRESH_WINDOWS_EVENT: &str = "taskbar:refresh-windows";
const TASKBAR_REFRESH_LAUNCHERS_EVENT: &str = "taskbar:refresh-launchers";
const TOP_BAR_PIN_MENU_ACTION_EVENT: &str = "top-bar:pin-menu-action";
const TOP_BAR_PIN_MENU_PREFIX: &str = "top-bar-pin";

#[derive(Clone, Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct RunTaskWindowActionRequest {
    pub hwnd: String,
    pub action: String,
    #[serde(default)]
    pub process_id: Option<u32>,
}

#[derive(Clone, Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ShowTopBarPinContextMenuRequest {
    pub path: String,
    pub x: f64,
    pub y: f64,
}

#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct TopBarPinMenuActionPayload {
    action: String,
    path: String,
}

#[tauri::command]
#[specta::specta]
pub async fn run_task_window_action(
    window: WebviewWindow,
    app_handle: AppHandle,
    request: RunTaskWindowActionRequest,
) -> Result<(), IpcError> {
    if window.label() != BOTTOM_BAR_LABEL {
        return Err(IpcError::unauthorized(
            "Unauthorized caller for command run_task_window_action",
        ));
    }
    // Foreground rights are process-wide, so focus/minimize/close run on a pool
    // thread. The Process Manager arm is a window-geometry command that holds its
    // runtime lock across window calls, so it hops to the UI thread instead.
    let result = if request.action == "process" {
        let focus_pid = request
            .process_id
            .filter(|pid| *pid != 0)
            .ok_or_else(|| "A process id is required to open Process Manager".to_string())?;
        let hop_app = app_handle.clone();
        let call_app = app_handle.clone();
        crate::ipc::main_thread::run_on_main(&hop_app, "run_task_window_action", move || {
            process_manager::show_process_manager(
                window,
                call_app,
                process_manager::ShowProcessManagerRequest {
                    anchor_left: 0.0,
                    anchor_width: 0.0,
                    focus_pid: Some(focus_pid),
                    toggle: false,
                },
            )
            .map_err(String::from)
        })
        .await
    } else if request.action == "focus" {
        // Focus changes share the latest-wins activation lane with the activate command.
        task_windows::activate_task_window_latest(request.hwnd, false)
            .await
            .map_err(IpcError::from)
    } else {
        run_blocking("run_task_window_action", move || {
            match request.action.as_str() {
                "minimize" => task_windows::perform_task_window_action(
                    request.hwnd,
                    TaskWindowAction::Minimize,
                ),
                "close" => {
                    task_windows::perform_task_window_action(request.hwnd, TaskWindowAction::Close)
                }
                "request-close" => {
                    task_windows::request_task_window_close(request.hwnd, request.process_id)
                }
                "pin" => launchers::pin_task_window_to_taskbar(request.hwnd),
                _ => Err("Unknown task window action".to_string()),
            }
        })
        .await
        .map_err(IpcError::from)
    };
    result?;
    let _ = app_handle.emit_to(BOTTOM_BAR_LABEL, TASKBAR_REFRESH_LAUNCHERS_EVENT, ());
    let _ = app_handle.emit_to(BOTTOM_BAR_LABEL, TASKBAR_REFRESH_WINDOWS_EVENT, ());
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn show_top_bar_pin_context_menu(
    app_handle: AppHandle,
    request: ShowTopBarPinContextMenuRequest,
) -> Result<(), IpcError> {
    let top_bar = app_handle
        .get_webview_window(TOP_BAR_LABEL)
        .ok_or_else(|| "Top bar window is unavailable".to_string())?;
    let encoded_path = BASE64_URL.encode(&request.path);
    let open_item = MenuItem::with_id(
        &app_handle,
        format!("{TOP_BAR_PIN_MENU_PREFIX}:open:{encoded_path}"),
        "Open",
        true,
        None::<&str>,
    )
    .map_err(|error| format!("Failed to build top-bar pin open item: {error}"))?;
    let open_in_vscode_item = MenuItem::with_id(
        &app_handle,
        format!("{TOP_BAR_PIN_MENU_PREFIX}:open-in-vscode:{encoded_path}"),
        "Open in VS Code",
        true,
        None::<&str>,
    )
    .map_err(|error| format!("Failed to build top-bar pin vscode item: {error}"))?;
    let unpin_item = MenuItem::with_id(
        &app_handle,
        format!("{TOP_BAR_PIN_MENU_PREFIX}:unpin:{encoded_path}"),
        "Unpin",
        true,
        None::<&str>,
    )
    .map_err(|error| format!("Failed to build top-bar pin unpin item: {error}"))?;
    let menu = Menu::with_items(
        &app_handle,
        &[&open_item, &open_in_vscode_item, &unpin_item],
    )
    .map_err(|error| format!("Failed to build top-bar pin context menu: {error}"))?;

    (top_bar
        .popup_menu_at(&menu, LogicalPosition::new(request.x, request.y))
        .map_err(|error| format!("Failed to show top-bar pin context menu: {error}")))
    .map_err(IpcError::from)
}

pub fn handle_taskbar_menu_event(app_handle: &AppHandle, event: MenuEvent) {
    let id = &event.id().0;

    if let Some((action, encoded_path)) = parse_menu_payload(id, TOP_BAR_PIN_MENU_PREFIX) {
        let path = match decode_menu_payload(encoded_path) {
            Ok(path) => path,
            Err(error) => {
                tracing::warn!(
                    "top-bar pin menu decode failed: {}",
                    crate::observability::one_line(&error)
                );
                return;
            }
        };

        let payload = TopBarPinMenuActionPayload {
            action: if action == "open-in-vscode" {
                "openInVscode".to_string()
            } else {
                action.to_string()
            },
            path,
        };
        let _ = app_handle.emit_to(TOP_BAR_LABEL, TOP_BAR_PIN_MENU_ACTION_EVENT, payload);
    }
}

fn parse_menu_payload<'a>(id: &'a str, prefix: &str) -> Option<(&'a str, &'a str)> {
    let (menu_prefix, rest) = id.split_once(':')?;
    if menu_prefix != prefix {
        return None;
    }

    rest.split_once(':')
}

fn decode_menu_payload(encoded_shortcut: &str) -> Result<String, String> {
    let decoded = BASE64_URL
        .decode(encoded_shortcut)
        .map_err(|error| format!("Failed to decode launcher payload: {error}"))?;

    String::from_utf8(decoded)
        .map_err(|error| format!("Launcher payload was not valid UTF-8: {error}"))
}

#[cfg(test)]
mod tests {
    use super::{decode_menu_payload, parse_menu_payload, TOP_BAR_PIN_MENU_PREFIX};
    use base64::engine::general_purpose::URL_SAFE_NO_PAD as BASE64_URL;
    use base64::Engine;

    #[test]
    fn parses_known_menu_prefix_payloads() {
        assert_eq!(
            parse_menu_payload("top-bar-pin:open-in-vscode:abcd", TOP_BAR_PIN_MENU_PREFIX),
            Some(("open-in-vscode", "abcd"))
        );
    }

    #[test]
    fn rejects_wrong_prefix_payloads() {
        assert_eq!(
            parse_menu_payload("quick-icon:launch:abcd", TOP_BAR_PIN_MENU_PREFIX),
            None
        );
        assert_eq!(
            parse_menu_payload("invalid-payload", TOP_BAR_PIN_MENU_PREFIX),
            None
        );
    }

    #[test]
    fn decodes_menu_payload_values() {
        let encoded = BASE64_URL.encode(r"C:\Apps\Code.exe");
        assert_eq!(decode_menu_payload(&encoded).unwrap(), r"C:\Apps\Code.exe");
    }
}
