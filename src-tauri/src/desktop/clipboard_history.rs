use super::{clipboard, clipboard_store as store, err};
use serde::Serialize;
use std::{
    path::PathBuf,
    sync::Mutex,
    thread,
    time::{SystemTime, UNIX_EPOCH},
};
use tauri::{AppHandle, Emitter, Manager};
use windows::{
    core::w,
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        System::{
            DataExchange::{AddClipboardFormatListener, RemoveClipboardFormatListener},
            LibraryLoader::GetModuleHandleW,
        },
        UI::WindowsAndMessaging::*,
    },
};

static FILES: Mutex<()> = Mutex::new(());

fn directory(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(app
        .path()
        .app_local_data_dir()
        .map_err(err)?
        .join("clipboard-records"))
}

pub(super) fn init(app: AppHandle) {
    let worker = app.clone();
    if thread::Builder::new()
        .name("frog-clipboard-listener".into())
        .spawn(move || {
            if listen(&worker).is_err() {
                let _ = worker.emit("frog-error", "无法启动剪切板记录。");
            }
        })
        .is_err()
    {
        let _ = app.emit("frog-error", "无法启动剪切板记录。");
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

fn listen(app: &AppHandle) -> Result<(), String> {
    let directory = directory(app)?;
    // A message-only window lives on its own thread. The workbench can stay
    // hidden, and clipboard owners cannot stall the main window's message loop.
    let hwnd = unsafe {
        let module = GetModuleHandleW(None).map_err(err)?;
        let class = w!("FrogBoard.ClipboardRecords.v1");
        if RegisterClassW(&WNDCLASSW {
            hInstance: module.into(),
            lpfnWndProc: Some(window_proc),
            lpszClassName: class,
            ..Default::default()
        }) == 0
        {
            return Err(err(windows::core::Error::from_thread()));
        }
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            class,
            w!(""),
            WINDOW_STYLE::default(),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            Some(module.into()),
            None,
        )
        .map_err(err)?
    };
    let result = (|| {
        unsafe { AddClipboardFormatListener(hwnd) }.map_err(err)?;
        let mut previous = None;
        let mut failed = false;
        let mut snapshot = || {
            let result = record(hwnd, &directory, &mut previous);
            if !matches!(result, Ok(false)) {
                let _ = app.emit("frog-clipboard-records", ());
            }
            if result.is_err() && !failed {
                let _ = app.emit("frog-error", "部分剪切板内容无法读取或保存。");
            }
            failed = result.is_err();
        };
        snapshot();
        let mut message = MSG::default();
        loop {
            match unsafe { GetMessageW(&mut message, None, 0, 0) }.0 {
                -1 => return Err(err(windows::core::Error::from_thread())),
                0 => break,
                _ if message.hwnd == hwnd && message.message == WM_CLIPBOARDUPDATE => snapshot(),
                _ => unsafe {
                    DispatchMessageW(&message);
                },
            }
        }
        Ok(())
    })();
    unsafe {
        let _ = RemoveClipboardFormatListener(hwnd);
        let _ = DestroyWindow(hwnd);
    }
    result
}

fn record(
    hwnd: HWND,
    directory: &std::path::Path,
    previous: &mut Option<u32>,
) -> Result<bool, String> {
    let (sequence, items) = clipboard::recordable(hwnd, *previous)?;
    *previous = Some(sequence);
    let at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    let _guard = FILES.lock().map_err(err)?;
    let mut changed = false;
    let mut failure = None;
    for item in items {
        let result = match item {
            Ok(Some(clipboard::Content::Text(text))) => {
                store::append(directory, store::Kind::Text, at, text.as_bytes()).map_err(err)
            }
            Ok(Some(clipboard::Content::Png(png))) => {
                store::append(directory, store::Kind::Image, at, &png).map_err(err)
            }
            Ok(_) => continue,
            Err(e) => Err(e),
        };
        match result {
            Ok(()) => changed = true,
            Err(e) => failure = Some(e),
        }
    }
    failure.map_or(Ok(changed), Err)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    id: u64,
    kind: &'static str,
    recorded_at: u64,
    preview: String,
}

#[tauri::command]
pub async fn list_clipboard_records(app: AppHandle) -> Result<Vec<Row>, String> {
    let dir = directory(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = FILES.lock().map_err(err)?;
        store::recent(&dir)
            .map_err(err)?
            .into_iter()
            .map(|entry| {
                Ok(Row {
                    id: entry.id,
                    kind: entry.kind.label(),
                    recorded_at: entry.recorded_at,
                    preview: entry.preview().map_err(err)?,
                })
            })
            .collect()
    })
    .await
    .map_err(err)?
}

#[derive(Serialize)]
pub struct RecordedInput {
    kind: &'static str,
    value: String,
}

#[tauri::command]
pub async fn load_clipboard_record(app: AppHandle, id: u64) -> Result<RecordedInput, String> {
    let dir = directory(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        let (kind, bytes) = {
            let _guard = FILES.lock().map_err(err)?;
            let entry = store::recent(&dir)
                .map_err(err)?
                .into_iter()
                .find(|e| e.id == id)
                .ok_or("这条记录已被更新的记录替换。")?;
            (entry.kind, entry.read().map_err(err)?)
        };
        let value = match kind {
            store::Kind::Text => String::from_utf8(bytes).map_err(err)?,
            store::Kind::Image => clipboard::data_url(&bytes),
        };
        Ok(RecordedInput {
            kind: kind.label(),
            value,
        })
    })
    .await
    .map_err(err)?
}
