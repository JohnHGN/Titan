use crate::voice_commands::VoiceAction;
use std::collections::VecDeque;
use std::thread;
use std::time::Duration;

const MAX_WORD_HISTORY: usize = 50;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextDiff<'a> {
    pub backspaces: usize,
    pub insert: &'a str,
}

/// Computes the longest common prefix by Unicode scalar values (`char`), ensuring
/// Persian letters, ZWNJ (`U+200C`), punctuation (`،` `؟`), and surrogate pairs
/// are never split mid-character.
pub fn compute_diff<'a>(old: &str, new: &'a str) -> TextDiff<'a> {
    let mut old_chars = old.char_indices();
    let mut new_chars = new.char_indices();
    let mut common_old_bytes = 0usize;
    let mut common_new_bytes = 0usize;

    loop {
        match (old_chars.next(), new_chars.next()) {
            (Some((oi, oc)), Some((ni, nc))) if oc == nc => {
                common_old_bytes = oi + oc.len_utf8();
                common_new_bytes = ni + nc.len_utf8();
            }
            _ => break,
        }
    }

    let backspaces = old[common_old_bytes..].chars().count();
    let insert = &new[common_new_bytes..];
    TextDiff { backspaces, insert }
}

/// Splits an injected phrase into individual word chunks (keeping any leading spaces attached
/// to their following word) so `DeleteLastWord` can remove the exact last word reliably even
/// when it contains Persian ZWNJ (`\u{200C}`) characters where `Ctrl+Backspace` often fails.
pub fn word_backspace_lengths(injected: &str) -> Vec<usize> {
    let mut out = Vec::new();
    let mut cur_len = 0usize;
    let mut seen_non_space = false;

    for ch in injected.chars() {
        if ch.is_whitespace() {
            if seen_non_space {
                out.push(cur_len);
                cur_len = 0;
                seen_non_space = false;
            }
            cur_len += 1; // attach separating space to the upcoming word
        } else {
            seen_non_space = true;
            cur_len += 1;
        }
    }
    if cur_len > 0 {
        out.push(cur_len);
    }
    out
}

/// Tracks the live uncommitted text injected into the foreground window and keeps a small
/// ring-buffer of recently committed word lengths for rock-solid `"پاک کن"` deletion.
pub struct LiveInjector {
    uncommitted: String,
    need_leading_space: bool,
    recent_word_lens: VecDeque<usize>,
    inter_char_delay_ms: u64,
    use_clipboard_for_long_bursts: bool,
    clipboard_burst_threshold: usize,
}

impl LiveInjector {
    pub fn new(
        inter_char_delay_ms: u64,
        use_clipboard_for_long_bursts: bool,
        clipboard_burst_threshold: usize,
    ) -> Self {
        Self {
            uncommitted: String::new(),
            need_leading_space: false,
            recent_word_lens: VecDeque::with_capacity(MAX_WORD_HISTORY),
            inter_char_delay_ms: inter_char_delay_ms.min(2),
            use_clipboard_for_long_bursts,
            clipboard_burst_threshold: clipboard_burst_threshold.max(16),
        }
    }

    pub fn reset_session(&mut self) {
        self.uncommitted.clear();
        self.need_leading_space = false;
        self.recent_word_lens.clear();
    }

    fn record_committed_words(&mut self, target: &str) {
        for len in word_backspace_lengths(target) {
            if self.recent_word_lens.len() >= MAX_WORD_HISTORY {
                self.recent_word_lens.pop_front();
            }
            self.recent_word_lens.push_back(len);
        }
    }

    fn format_with_spacing(&self, raw: &str) -> String {
        if raw.is_empty() {
            return String::new();
        }
        if self.need_leading_space
            && !raw.starts_with([' ', '\n', '.', '،', '؟', '!', ',', ';', '؛', ':', '?'])
        {
            let mut s = String::with_capacity(raw.len() + 1);
            s.push(' ');
            s.push_str(raw);
            s
        } else {
            raw.to_string()
        }
    }

    /// Instant Live Stream mode: replaces only the changed suffix of the uncommitted tail.
    pub fn apply_partial(&mut self, partial: &str) {
        let target = self.format_with_spacing(partial);
        if target == self.uncommitted {
            return;
        }
        let diff = compute_diff(&self.uncommitted, &target);
        if diff.backspaces > 0 || !diff.insert.is_empty() {
            self.send_edit(diff.backspaces, diff.insert);
            self.uncommitted = target;
        }
    }

    /// Instant Live Stream mode: reconciles the uncommitted tail with a finalized `Commit`
    /// segment and records its exact word lengths for reliable `"پاک کن"` deletion.
    pub fn apply_commit(&mut self, commit: &str) {
        if commit.is_empty() {
            self.clear_uncommitted();
            return;
        }
        let target = self.format_with_spacing(commit);
        let diff = compute_diff(&self.uncommitted, &target);
        if diff.backspaces > 0 || !diff.insert.is_empty() {
            self.send_edit(diff.backspaces, diff.insert);
        }
        self.record_committed_words(&target);
        self.uncommitted.clear();
        self.need_leading_space = !commit.ends_with([' ', '\n']);
    }

    /// Removes any currently uncommitted partial tail (e.g. live-injected `"پاک کن"` text)
    /// using physical `VK_BACK` keystrokes before a voice command executes.
    pub fn clear_uncommitted(&mut self) {
        if !self.uncommitted.is_empty() {
            let bs = self.uncommitted.chars().count();
            self.send_edit(bs, "");
            self.uncommitted.clear();
        }
    }

    /// Clean Commit mode: directly injects a finalized phrase and records its word lengths.
    pub fn insert_commit_only(&mut self, commit: &str) {
        if commit.is_empty() {
            return;
        }
        let target = self.format_with_spacing(commit);
        self.send_edit(0, &target);
        self.record_committed_words(&target);
        self.uncommitted.clear();
        self.need_leading_space = !commit.ends_with([' ', '\n']);
    }

    /// Executes a parsed voice command using non-Unicode Win32 virtual keys (`MapVirtualKeyW`).
    pub fn execute_voice_action(&mut self, action: VoiceAction, english_mode: bool) {
        if let Some(punct) = action.text_output(english_mode) {
            self.send_edit(0, punct);
            // Attach punctuation length to the last word entry so deleting works naturally.
            if let Some(last) = self.recent_word_lens.back_mut() {
                *last += punct.chars().count();
            } else {
                self.recent_word_lens.push_back(punct.chars().count());
            }
            self.need_leading_space = true;
            return;
        }

        #[cfg(windows)]
        {
            if crate::window_win::is_foreground_our_process() {
                return;
            }
            use windows::Win32::UI::Input::KeyboardAndMouse::{VK_BACK, VK_CONTROL, VK_RETURN, VK_Z};
            match action {
                VoiceAction::NewLine => {
                    send_virtual_key(VK_RETURN.0);
                    self.recent_word_lens.clear();
                    self.need_leading_space = false;
                }
                VoiceAction::NewParagraph => {
                    send_virtual_key(VK_RETURN.0);
                    thread::sleep(Duration::from_millis(12));
                    send_virtual_key(VK_RETURN.0);
                    self.recent_word_lens.clear();
                    self.need_leading_space = false;
                }
                VoiceAction::DeleteLastWord => {
                    if let Some(exact_len) = self.recent_word_lens.pop_back() {
                        log::info!("DeleteLastWord: erasing exact {exact_len} UTF-16 chars via VK_BACK");
                        win_send_backspaces(exact_len, self.inter_char_delay_ms);
                        self.need_leading_space = !self.recent_word_lens.is_empty();
                    } else {
                        // Fallback when deleting text that existed before dictation started.
                        log::info!("DeleteLastWord: history empty, falling back to Ctrl+Backspace");
                        send_key_combo(VK_CONTROL.0, VK_BACK.0);
                        self.need_leading_space = false;
                    }
                }
                VoiceAction::Undo => {
                    send_key_combo(VK_CONTROL.0, VK_Z.0);
                    self.recent_word_lens.clear();
                    self.need_leading_space = false;
                }
                VoiceAction::StopListening => {}
                _ => {}
            }
        }
        #[cfg(not(windows))]
        {
            log::debug!("Non-Windows voice command stub: {:?}", action);
        }
    }

    fn send_edit(&self, backspaces: usize, insert: &str) {
        #[cfg(windows)]
        {
            if crate::window_win::is_foreground_our_process() {
                log::debug!("Skipping text injection because Titan owns foreground focus");
                return;
            }
            let is_notepad = crate::window_win::is_foreground_notepad_or_richedit();
            if backspaces > 0 {
                win_send_backspaces(backspaces, self.inter_char_delay_ms);
                if is_notepad && !insert.is_empty() {
                    thread::sleep(Duration::from_millis(8));
                }
            }
            if !insert.is_empty() {
                // Use atomic clipboard-preserving Ctrl+V paste for ALL non-ASCII/Persian text,
                // whenever Windows 11 Notepad / WinUI RichEdit has focus (fixes "؟؟؟؟؟" bug),
                // or for long bursts when enabled.
                let use_clipboard = !insert.is_ascii()
                    || is_notepad
                    || (self.use_clipboard_for_long_bursts
                        && insert.chars().count() >= self.clipboard_burst_threshold);

                if use_clipboard {
                    if !win_paste_unicode_preserving_clipboard(insert) {
                        win_send_unicode(insert, self.inter_char_delay_ms);
                    }
                } else {
                    win_send_unicode(insert, self.inter_char_delay_ms);
                }
            }
        }
        #[cfg(not(windows))]
        {
            let _ = (backspaces, insert);
            log::debug!("Non-Windows text injection stub: bs={backspaces}, insert={insert:?}");
        }
    }
}

/// Sends a physical virtual key press/release with hardware scan code (`MapVirtualKeyW`),
/// strictly WITHOUT `KEYEVENTF_UNICODE`.
#[cfg(windows)]
pub fn send_virtual_key(vk: u16) {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        MapVirtualKeyW, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
        MAPVK_VK_TO_VSC, VIRTUAL_KEY,
    };
    let scan = unsafe { MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC) as u16 };
    let down = [INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                wScan: scan,
                dwFlags: Default::default(),
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }];
    let up = [INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                wScan: scan,
                dwFlags: KEYEVENTF_KEYUP,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }];
    unsafe {
        SendInput(&down, std::mem::size_of::<INPUT>() as i32);
        thread::sleep(Duration::from_millis(8));
        SendInput(&up, std::mem::size_of::<INPUT>() as i32);
    }
}

/// Sends a modifier+key combo (e.g. `Ctrl+Backspace` or `Ctrl+Z`) using physical scan codes
/// and brief holds so every Windows app (Notepad, Telegram, Chrome, Word, VS Code) registers it.
#[cfg(windows)]
pub fn send_key_combo(modifier_vk: u16, key_vk: u16) {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        MapVirtualKeyW, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
        MAPVK_VK_TO_VSC, VIRTUAL_KEY,
    };
    let mod_scan = unsafe { MapVirtualKeyW(modifier_vk as u32, MAPVK_VK_TO_VSC) as u16 };
    let key_scan = unsafe { MapVirtualKeyW(key_vk as u32, MAPVK_VK_TO_VSC) as u16 };

    let mk = |vk: u16, scan: u16, up: bool| [INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                wScan: scan,
                dwFlags: if up { KEYEVENTF_KEYUP } else { Default::default() },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }];

    unsafe {
        SendInput(&mk(modifier_vk, mod_scan, false), std::mem::size_of::<INPUT>() as i32);
        thread::sleep(Duration::from_millis(10));
        SendInput(&mk(key_vk, key_scan, false), std::mem::size_of::<INPUT>() as i32);
        thread::sleep(Duration::from_millis(12));
        SendInput(&mk(key_vk, key_scan, true), std::mem::size_of::<INPUT>() as i32);
        thread::sleep(Duration::from_millis(8));
        SendInput(&mk(modifier_vk, mod_scan, true), std::mem::size_of::<INPUT>() as i32);
    }
}

#[cfg(windows)]
fn win_send_backspaces(count: usize, delay_ms: u64) {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        MapVirtualKeyW, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
        MAPVK_VK_TO_VSC, VK_BACK,
    };
    let scan = unsafe { MapVirtualKeyW(VK_BACK.0 as u32, MAPVK_VK_TO_VSC) as u16 };

    if delay_ms == 0 {
        let mut inputs = Vec::with_capacity(count * 2);
        for _ in 0..count {
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VK_BACK,
                        wScan: scan,
                        dwFlags: Default::default(),
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            });
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VK_BACK,
                        wScan: scan,
                        dwFlags: KEYEVENTF_KEYUP,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            });
        }
        for chunk in inputs.chunks(64) {
            unsafe {
                SendInput(chunk, std::mem::size_of::<INPUT>() as i32);
            }
        }
    } else {
        for _ in 0..count {
            send_virtual_key(VK_BACK.0);
            thread::sleep(Duration::from_millis(delay_ms));
        }
    }
}

#[cfg(windows)]
fn win_send_unicode(text: &str, delay_ms: u64) {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE,
    };

    let units: Vec<u16> = text.encode_utf16().collect();
    if units.is_empty() {
        return;
    }

    if delay_ms == 0 {
        let mut inputs = Vec::with_capacity(units.len() * 2);
        for &u in &units {
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: Default::default(),
                        wScan: u,
                        dwFlags: KEYEVENTF_UNICODE,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            });
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: Default::default(),
                        wScan: u,
                        dwFlags: KEYEVENTF_UNICODE | KEYEVENTF_KEYUP,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            });
        }
        for chunk in inputs.chunks(64) {
            unsafe {
                SendInput(chunk, std::mem::size_of::<INPUT>() as i32);
            }
        }
    } else {
        for &u in &units {
            let pair = [
                INPUT {
                    r#type: INPUT_KEYBOARD,
                    Anonymous: INPUT_0 {
                        ki: KEYBDINPUT {
                            wVk: Default::default(),
                            wScan: u,
                            dwFlags: KEYEVENTF_UNICODE,
                            time: 0,
                            dwExtraInfo: 0,
                        },
                    },
                },
                INPUT {
                    r#type: INPUT_KEYBOARD,
                    Anonymous: INPUT_0 {
                        ki: KEYBDINPUT {
                            wVk: Default::default(),
                            wScan: u,
                            dwFlags: KEYEVENTF_UNICODE | KEYEVENTF_KEYUP,
                            time: 0,
                            dwExtraInfo: 0,
                        },
                    },
                },
            ];
            unsafe {
                SendInput(&pair, std::mem::size_of::<INPUT>() as i32);
            }
            thread::sleep(Duration::from_millis(delay_ms));
        }
    }
}

#[cfg(windows)]
static CLIPBOARD_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
#[cfg(windows)]
static SAVED_CLIPBOARD: std::sync::Mutex<Option<Vec<u16>>> = std::sync::Mutex::new(None);

#[cfg(windows)]
struct ClipboardGuard;

#[cfg(windows)]
impl ClipboardGuard {
    fn open_with_retry(attempts: usize, delay_ms: u64) -> Option<Self> {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::System::DataExchange::OpenClipboard;
        for _ in 0..attempts {
            if unsafe { OpenClipboard(HWND::default()).is_ok() } {
                return Some(Self);
            }
            thread::sleep(Duration::from_millis(delay_ms));
        }
        None
    }
}

#[cfg(windows)]
impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        use windows::Win32::System::DataExchange::CloseClipboard;
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

/// Atomic, non-blocking clipboard-preserving `CF_UNICODETEXT` paste via `Ctrl+V`.
/// Uses strict RAII `ClipboardGuard`, 5×10ms retries, proper `GlobalFree` on error,
/// and generational tokens so rapid partial pastes restore the true original clipboard.
#[cfg(windows)]
fn win_paste_unicode_preserving_clipboard(text: &str) -> bool {
    use std::sync::atomic::Ordering;
    use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL};
    use windows::Win32::System::DataExchange::{
        EmptyClipboard, GetClipboardData, SetClipboardData,
    };
    use windows::Win32::System::Memory::{
        GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
    };
    use windows::Win32::UI::Input::KeyboardAndMouse::{VK_CONTROL, VK_V};

    const CF_UNICODETEXT_ID: u32 = 13;

    let write_utf16 = |data: &[u16]| -> bool {
        unsafe {
            let bytes = data.len().saturating_mul(2);
            if bytes == 0 {
                return false;
            }
            let Ok(hg) = GlobalAlloc(GMEM_MOVEABLE, bytes) else {
                return false;
            };
            let ptr = GlobalLock(hg) as *mut u16;
            if ptr.is_null() {
                let _ = GlobalFree(hg);
                return false;
            }
            std::ptr::copy_nonoverlapping(data.as_ptr(), ptr, data.len());
            let _ = GlobalUnlock(hg);
            let _ = EmptyClipboard();
            if SetClipboardData(CF_UNICODETEXT_ID, HANDLE(hg.0)).is_err() {
                let _ = GlobalFree(hg);
                return false;
            }
            true
        }
    };

    let ok = {
        let Some(_clip) = ClipboardGuard::open_with_retry(5, 10) else {
            crate::logger::log_warn(
                "OpenClipboard busy after 5 retries; falling back to SendInput Unicode",
            );
            return false;
        };

        // Snapshot true original clipboard only if no paste burst is currently in flight.
        let need_backup = SAVED_CLIPBOARD
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_none();
        if need_backup {
            let saved: Option<Vec<u16>> = unsafe {
                (|| {
                    let h = GetClipboardData(CF_UNICODETEXT_ID).ok()?;
                    if h.0.is_null() {
                        return None;
                    }
                    let hg = HGLOBAL(h.0);
                    let sz = GlobalSize(hg);
                    if sz < 2 {
                        return None;
                    }
                    let ptr = GlobalLock(hg) as *const u16;
                    if ptr.is_null() {
                        return None;
                    }
                    let slice = std::slice::from_raw_parts(ptr, sz / 2);
                    let copy = slice.to_vec();
                    let _ = GlobalUnlock(hg);
                    Some(copy)
                })()
            };
            if let Some(prev) = saved {
                *SAVED_CLIPBOARD.lock().unwrap_or_else(|e| e.into_inner()) = Some(prev);
            }
        }

        let mut payload: Vec<u16> = text.encode_utf16().collect();
        payload.push(0);
        write_utf16(&payload)
        // `_clip` drops here and ALWAYS calls `CloseClipboard()`!
    };

    if !ok {
        return false;
    }

    let my_gen = CLIPBOARD_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    send_key_combo(VK_CONTROL.0, VK_V.0);

    thread::spawn(move || {
        thread::sleep(Duration::from_millis(80));
        if CLIPBOARD_GEN.load(Ordering::SeqCst) != my_gen {
            return;
        }
        let prev_opt = SAVED_CLIPBOARD
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(prev) = prev_opt {
            let _ = std::panic::catch_unwind(|| {
                if let Some(_clip) = ClipboardGuard::open_with_retry(5, 10) {
                    let bytes = prev.len().saturating_mul(2);
                    if bytes > 0 {
                        if let Ok(hg) = unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes) } {
                            let ptr = unsafe { GlobalLock(hg) as *mut u16 };
                            if ptr.is_null() {
                                unsafe {
                                    let _ = GlobalFree(hg);
                                }
                            } else {
                                unsafe {
                                    std::ptr::copy_nonoverlapping(prev.as_ptr(), ptr, prev.len());
                                    let _ = GlobalUnlock(hg);
                                    let _ = EmptyClipboard();
                                    if SetClipboardData(CF_UNICODETEXT_ID, HANDLE(hg.0)).is_err() {
                                        let _ = GlobalFree(hg);
                                    }
                                }
                            }
                        }
                    }
                    // `_clip` ALWAYS closes clipboard on drop
                }
            });
        }
    });

    true
}

#[cfg(test)]
mod tests {
    use super::{compute_diff, word_backspace_lengths};

    #[test]
    fn persian_zwnj_and_punctuation_diff() {
        let d = compute_diff("سلام من می‌رم", "سلام من می‌روم، خوبی؟");
        assert_eq!(d.backspaces, 1);
        assert_eq!(d.insert, "وم، خوبی؟");
    }

    #[test]
    fn persian_zwnj_change_diff() {
        let d = compute_diff("میروم", "می‌روم");
        assert_eq!(d.backspaces, 3);
        assert_eq!(d.insert, "\u{200C}روم");
    }

    #[test]
    fn english_prefix_refinement() {
        let d = compute_diff("hello worl", "hello world.");
        assert_eq!(d.backspaces, 0);
        assert_eq!(d.insert, "d.");
    }

    #[test]
    fn identical_strings_no_ops() {
        let d = compute_diff("والهالا", "والهالا");
        assert_eq!(d.backspaces, 0);
        assert_eq!(d.insert, "");
    }

    #[test]
    fn full_replacement_with_empty() {
        let d = compute_diff("abc", "");
        assert_eq!(d.backspaces, 3);
        assert_eq!(d.insert, "");
    }

    #[test]
    fn word_lengths_include_separating_spaces() {
        // "سلام" (4), " دنیای" (6), " زیبا" (5)
        assert_eq!(word_backspace_lengths("سلام دنیای زیبا"), vec![4, 6, 5]);
        // Leading space attached to word with ZWNJ: " می‌روم" (7)
        assert_eq!(word_backspace_lengths(" می‌روم"), vec![7]);
    }
}
