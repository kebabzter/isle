//! Asks PAM whether a password is right, by the same rules as `login`.

use std::{
    ffi::{CStr, CString, c_char, c_int, c_uint, c_void},
    path::Path,
    ptr,
    sync::atomic::{Ordering, compiler_fence},
    thread,
    time::Duration,
};

/// Rules of its own, if the system has any, and otherwise those of `login`.
const SERVICE: &str = "isle";
const COMMON: &str = "login";

/// A password while someone types it. It never moves to another place in memory,
/// and it is overwritten when it is no longer needed.
pub struct Password {
    bytes: Vec<u8>,
}

/// Longer ones do not fit into an answer to PAM.
const LONGEST: usize = 511;

impl Password {
    pub fn new() -> Self {
        Password { bytes: Vec::with_capacity(LONGEST + 1) }
    }

    pub fn push(&mut self, text: &str) {
        // A zero would end it early.
        if self.bytes.len() + text.len() <= LONGEST && !text.contains('\0') {
            self.bytes.extend_from_slice(text.as_bytes());
        }
    }

    /// Take the last character back.
    pub fn pop(&mut self) {
        let text = std::str::from_utf8(&self.bytes).unwrap_or_default();
        let to = text.char_indices().next_back().map_or(0, |(at, _)| at);
        wipe(&mut self.bytes[to..]);
        self.bytes.truncate(to);
    }

    pub fn clear(&mut self) {
        wipe(&mut self.bytes);
        self.bytes.clear();
    }

    /// Number of characters.
    pub fn len(&self) -> usize {
        std::str::from_utf8(&self.bytes).map_or(0, |text| text.chars().count())
    }

    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    /// Hand it over and start again.
    pub fn take(&mut self) -> Password {
        std::mem::replace(self, Password::new())
    }

    /// With the zero at the end that C expects. There is always room for it.
    fn as_c(&mut self) -> *const c_char {
        if self.bytes.last() != Some(&0) {
            self.bytes.push(0);
        }
        self.bytes.as_ptr().cast()
    }
}

impl Drop for Password {
    fn drop(&mut self) {
        self.clear();
    }
}

/// Overwrite this in a way that the compiler does not leave out.
pub fn wipe(bytes: &mut [u8]) {
    for byte in bytes {
        // SAFETY: it is a valid place to write to, being a reference.
        unsafe { ptr::write_volatile(byte, 0) };
    }
    compiler_fence(Ordering::SeqCst);
}

#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    /// PAM has something to say, such as that there were too many attempts.
    Says(String),
    /// It was wrong. This comes early, before the pause that follows.
    Wrong,
    /// It is ready for the next one, or this was the right one.
    Done(bool),
}

/// Check it in the background.
pub fn check(mut password: Password, tell: impl Fn(Answer) + Send + 'static) {
    let body = move || {
        let right = authenticate(&mut password, &tell).unwrap_or_else(|e| {
            tell(Answer::Says(e));
            false
        });
        drop(password);
        if !right {
            tell(Answer::Wrong);
        }
        tell(Answer::Done(right));
    };
    thread::Builder::new().name("password".into()).spawn(body).expect("cannot start a thread");
}

#[repr(C)]
struct Message {
    style: c_int,
    text: *const c_char,
}

#[repr(C)]
struct Response {
    text: *mut c_char,
    code: c_int,
}

type Converse =
    extern "C" fn(c_int, *const *const Message, *mut *mut Response, *mut c_void) -> c_int;

#[repr(C)]
struct Conversation {
    converse: Converse,
    data: *mut c_void,
}

const SUCCESS: c_int = 0;
const BUFFER_ERROR: c_int = 5;
const CONVERSATION_ERROR: c_int = 19;
const PROMPT_ECHO_OFF: c_int = 1;
const PROMPT_ECHO_ON: c_int = 2;
const FAIL_DELAY: c_int = 10;
/// PAM itself never sends more at once.
const MOST_MESSAGES: c_int = 32;

#[link(name = "pam")]
unsafe extern "C" {
    fn pam_start_confdir(
        service: *const c_char,
        user: *const c_char,
        conversation: *const Conversation,
        directory: *const c_char,
        handle: *mut *mut c_void,
    ) -> c_int;
    fn pam_set_item(handle: *mut c_void, item: c_int, value: *const c_void) -> c_int;
    fn pam_authenticate(handle: *mut c_void, flags: c_int) -> c_int;
    fn pam_end(handle: *mut c_void, status: c_int) -> c_int;
    fn pam_strerror(handle: *mut c_void, status: c_int) -> *const c_char;
}

/// What the functions that PAM calls need.
struct Talk<'a> {
    password: *const c_char,
    tell: &'a dyn Fn(Answer),
}

/// Answer what PAM asks. Nothing in here may panic.
extern "C" fn converse(
    count: c_int,
    messages: *const *const Message,
    responses: *mut *mut Response,
    data: *mut c_void,
) -> c_int {
    if !(1..=MOST_MESSAGES).contains(&count) || data.is_null() {
        return CONVERSATION_ERROR;
    }
    let count = count as usize;
    // SAFETY: `data` is the `Talk` that `authenticate` keeps until PAM is done.
    // PAM passes `count` valid messages. It takes over the responses and frees
    // them, so they come from `malloc`.
    unsafe {
        let talk = &*data.cast::<Talk>();
        let answers = libc::calloc(count, size_of::<Response>()).cast::<Response>();
        if answers.is_null() {
            return BUFFER_ERROR;
        }
        for at in 0..count {
            let message = &**messages.add(at);
            match message.style {
                PROMPT_ECHO_OFF => (*answers.add(at)).text = libc::strdup(talk.password),
                // It knows the name already, and nobody can type anything else.
                PROMPT_ECHO_ON => {}
                _ if message.text.is_null() => {}
                _ => {
                    let text = CStr::from_ptr(message.text).to_string_lossy().into_owned();
                    (talk.tell)(Answer::Says(text));
                }
            }
        }
        *responses = answers;
    }
    SUCCESS
}

/// PAM calls this when it knows the result. After a wrong password it wants a
/// pause, but there is no reason to keep the bad news back until then.
extern "C" fn pause(status: c_int, micros: c_uint, data: *mut c_void) {
    if status == SUCCESS || data.is_null() {
        return;
    }
    // SAFETY: the same `Talk` as above.
    let talk = unsafe { &*data.cast::<Talk>() };
    (talk.tell)(Answer::Wrong);
    thread::sleep(Duration::from_micros(micros.into()));
}

/// Name of the user that this runs as.
fn user() -> Option<CString> {
    // SAFETY: nothing else here looks up users, so the entry stays valid until
    // the name is copied.
    unsafe {
        let entry = libc::getpwuid(libc::getuid());
        (!entry.is_null()).then(|| CStr::from_ptr((*entry).pw_name).to_owned())
    }
}

fn service() -> CString {
    let own = ["/etc/pam.d", "/usr/lib/pam.d"].iter().any(|d| Path::new(d).join(SERVICE).is_file());
    CString::new(if own { SERVICE } else { COMMON }).unwrap_or_default()
}

/// Folder with the rules, if it is not the one of the system. Only tests bring
/// their own. A real build always follows the system.
fn rules() -> Option<CString> {
    let own = cfg!(debug_assertions).then(|| std::env::var("ISLE_PAM_DIR").ok()).flatten()?;
    CString::new(own).ok()
}

fn authenticate(password: &mut Password, tell: &dyn Fn(Answer)) -> Result<bool, String> {
    let user = user().ok_or("no such user")?;
    let service = service();
    let talk = Talk { password: password.as_c(), tell };
    let data: *const Talk = &talk;
    let conversation = Conversation { converse, data: data.cast_mut().cast() };
    let mut handle = ptr::null_mut();
    // SAFETY: all pointers stay valid until `pam_end`, and the handle is only
    // used if PAM made one.
    unsafe {
        let rules = rules();
        let rules = rules.as_ref().map_or(ptr::null(), |d| d.as_ptr());
        let status =
            pam_start_confdir(service.as_ptr(), user.as_ptr(), &conversation, rules, &mut handle);
        if status != SUCCESS || handle.is_null() {
            return Err("cannot check passwords".into());
        }
        let wait: extern "C" fn(c_int, c_uint, *mut c_void) = pause;
        pam_set_item(handle, FAIL_DELAY, wait as *const c_void);
        let status = pam_authenticate(handle, 0);
        // Wrong passwords (7), unknown users (10) and too many attempts (11) are
        // no news. Everything else is worth a line in the log.
        if ![SUCCESS, 7, 10, 11].contains(&status) {
            let text = pam_strerror(handle, status);
            if !text.is_null() {
                eprintln!("isle: lock: {}", CStr::from_ptr(text).to_string_lossy());
            }
        }
        pam_end(handle, status);
        Ok(status == SUCCESS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passwords_shrink_by_characters() {
        let mut p = Password::new();
        p.push("aя");
        p.push("日");
        assert_eq!(p.len(), 3);
        p.pop();
        assert_eq!((p.len(), p.bytes.as_slice()), (2, "aя".as_bytes()));
        p.pop();
        p.pop();
        p.pop();
        assert!(p.is_empty());
    }

    #[test]
    fn passwords_stay_where_they_are() {
        let mut p = Password::new();
        let place = p.bytes.as_ptr();
        (0..2000).for_each(|_| p.push("я"));
        p.push("x\0y");
        assert_eq!(p.len(), LONGEST / 2);
        p.as_c();
        assert_eq!(p.as_c(), place.cast());
        assert_eq!(p.bytes.len(), LONGEST / 2 * 2 + 1);
        // What was there is gone, not only forgotten.
        let (n, all) = (p.bytes.len(), p.bytes.as_ptr());
        p.clear();
        // SAFETY: the memory still belongs to the vector.
        assert!((0..n).all(|i| unsafe { *all.add(i) } == 0));
    }
}
