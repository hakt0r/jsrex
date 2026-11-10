//! The Linux-PAM ABI, reached through `dlopen`.
//!
//! PAM's conversation is synchronous: `pam_authenticate` calls the `pam_conv`
//! function and reads the response it wrote **before it returns**. That is why
//! this cannot live in `rt:ffi`'s callback pool (a JS callback records its
//! arguments and is delivered after the native call returns, so the response
//! would be too late). The conversation here is a plain Rust `extern "C"` fn
//! answering from a [`Secret`] that outlives the call.
//!
//! `libpam` is opened per operation and never linked: a system without PAM still
//! builds, and [`probe`] simply reports `false`.

use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::mem::size_of;
use std::ptr;

use libloading::Library;

use crate::error::Error;
use crate::{code_name, Answers, Outcome, Secret, SessionSpec};

pub(crate) type Handle = *mut c_void;

const PAM_SUCCESS: c_int = 0;
const PAM_BUF_ERR: c_int = 5;
const PAM_CONV_ERR: c_int = 19;

const PAM_PROMPT_ECHO_OFF: c_int = 1;
const PAM_PROMPT_ECHO_ON: c_int = 2;
const PAM_ERROR_MSG: c_int = 3;
const PAM_TEXT_INFO: c_int = 4;

const PAM_TTY: c_int = 3;
const PAM_AUTHTOK: c_int = 6;
const PAM_XDISPLAY: c_int = 11;

const PAM_ESTABLISH_CRED: c_int = 0x0002;
const PAM_DELETE_CRED: c_int = 0x0004;

const LIBRARY_NAMES: [&str; 2] = ["libpam.so.0", "libpam.so"];

#[repr(C)]
struct Message {
    style: c_int,
    text: *const c_char,
}

#[repr(C)]
struct Response {
    resp: *mut c_char,
    retcode: c_int,
}

type ConvFn =
    unsafe extern "C" fn(c_int, *const *const Message, *mut *mut Response, *mut c_void) -> c_int;

#[repr(C)]
struct Conv {
    conv: ConvFn,
    appdata: *mut c_void,
}

type StartFn =
    unsafe extern "C" fn(*const c_char, *const c_char, *const Conv, *mut Handle) -> c_int;
type EndFn = unsafe extern "C" fn(Handle, c_int) -> c_int;
type SetItemFn = unsafe extern "C" fn(Handle, c_int, *const c_void) -> c_int;
type AuthFn = unsafe extern "C" fn(Handle, c_int) -> c_int;
type EnvListFn = unsafe extern "C" fn(Handle) -> *mut *mut c_char;
type StrErrorFn = unsafe extern "C" fn(Handle, c_int) -> *const c_char;

struct Api {
    start: StartFn,
    end: EndFn,
    set_item: SetItemFn,
    authenticate: AuthFn,
    acct_mgmt: AuthFn,
    setcred: AuthFn,
    open_session: AuthFn,
    close_session: AuthFn,
    getenvlist: EnvListFn,
    strerror: StrErrorFn,
    _library: Library,
}

struct Live {
    api: Api,
    handle: Handle,
    _tty: Option<CString>,
    _display: Option<CString>,
}

struct Registry {
    next: u32,
    live: HashMap<u32, Live>,
}

thread_local! {
    static SESSIONS: std::cell::RefCell<Registry> =
        std::cell::RefCell::new(Registry { next: 1, live: HashMap::new() });
}

/// Whether a usable `libpam` could be opened.
pub(crate) fn probe() -> bool {
    open().is_ok()
}

/// Authenticate `user` against `service`, then run the account checks.
pub(crate) fn verify(service: &str, user: &str, password: &Secret) -> Result<Outcome, Error> {
    let api = open()?;
    let service = CString::new(service).map_err(|_| Error::Nul { field: "service" })?;
    let user = CString::new(user).map_err(|_| Error::Nul { field: "user" })?;
    let handle = start(
        &api,
        &service,
        &user,
        &Answers {
            user: user.as_c_str(),
            password: Some(password),
        },
    )?;

    // Some modules read PAM_AUTHTOK directly instead of prompting; setting it
    // first keeps the conversation from being asked for a token we already have.
    // SAFETY: `handle` is live until `pam_end`; the token outlives every call.
    unsafe { (api.set_item)(handle, PAM_AUTHTOK, password.as_ptr() as *const c_void) };

    // SAFETY: `handle` came from `pam_start` and stays live through the calls.
    let mut code = unsafe { (api.authenticate)(handle, 0) };
    if code == PAM_SUCCESS {
        code = unsafe { (api.acct_mgmt)(handle, 0) };
    }
    let message = describe(&api, handle, code);
    unsafe { (api.end)(handle, code) };
    Ok(Outcome::new(code, message))
}

/// Open a PAM session and keep the handle alive until [`close_session`].
pub(crate) fn open_session(spec: &SessionSpec<'_>) -> Result<crate::Opened, Error> {
    let api = open()?;
    let service = CString::new(spec.service).map_err(|_| Error::Nul { field: "service" })?;
    let user = CString::new(spec.user).map_err(|_| Error::Nul { field: "user" })?;
    let tty = optional(spec.tty)?;
    let display = optional(spec.display)?;
    let handle = start(
        &api,
        &service,
        &user,
        &Answers {
            user: user.as_c_str(),
            password: None,
        },
    )?;

    if let Some(tty) = tty.as_deref() {
        set_item(&api, handle, PAM_TTY, tty.as_ptr());
    }
    if let Some(display) = display.as_deref() {
        set_item(&api, handle, PAM_XDISPLAY, display.as_ptr());
    }
    // `pam_unix` may report PAM_CRED_UNAVAIL here; a missing credential is not a
    // reason to refuse the session, so the code is intentionally not checked.
    unsafe { (api.setcred)(handle, PAM_ESTABLISH_CRED) };

    // SAFETY: `handle` is live; `pam_open_session` is the only call that decides.
    let code = unsafe { (api.open_session)(handle, 0) };
    if code != PAM_SUCCESS {
        let message = describe(&api, handle, code);
        unsafe { (api.end)(handle, code) };
        return Ok(crate::Opened::refused(code, message));
    }

    let env = environment(&api, handle);
    let message = describe(&api, handle, code);
    let id = register(Live {
        api,
        handle,
        _tty: tty,
        _display: display,
    })?;
    Ok(crate::Opened::opened(id, code, message, env))
}

/// Close a session opened by [`open_session`], in the same process.
pub(crate) fn close_session(id: u32) -> Result<Outcome, Error> {
    let live = SESSIONS.with(|sessions| sessions.borrow_mut().live.remove(&id));
    let live = live.ok_or(Error::Session(id))?;
    // SAFETY: the handle came from `pam_start` and the session table owned it.
    let close = unsafe { (live.api.close_session)(live.handle, 0) };
    let delete = unsafe { (live.api.setcred)(live.handle, PAM_DELETE_CRED) };
    let code = if close == PAM_SUCCESS { delete } else { close };
    let message = describe(&live.api, live.handle, code);
    unsafe { (live.api.end)(live.handle, code) };
    Ok(Outcome::new(code, message))
}

fn start(api: &Api, service: &CStr, user: &CStr, answers: &Answers<'_>) -> Result<Handle, Error> {
    let conv = Conv {
        conv: converse,
        appdata: answers as *const Answers<'_> as *mut c_void,
    };
    let mut handle: Handle = ptr::null_mut();
    // SAFETY: all three pointers are live for the call; `conv` names the
    // conversation below and PAM copies what it keeps.
    let code = unsafe { (api.start)(service.as_ptr(), user.as_ptr(), &conv, &mut handle) };
    if code != PAM_SUCCESS {
        return Err(Error::Pam {
            call: "pam_start",
            code,
        });
    }
    if handle.is_null() {
        return Err(Error::NullHandle);
    }
    Ok(handle)
}

fn optional(value: Option<&str>) -> Result<Option<CString>, Error> {
    match value {
        Some(text) => CString::new(text).map(Some).map_err(|_| Error::Nul {
            field: "session item",
        }),
        None => Ok(None),
    }
}

fn set_item(api: &Api, handle: Handle, item: c_int, value: *const c_char) {
    // SAFETY: `handle` is live; the item points at a `CString` that outlives the
    // handle (it lives in the session table).
    unsafe { (api.set_item)(handle, item, value as *const c_void) };
}

fn describe(api: &Api, handle: Handle, code: c_int) -> String {
    // SAFETY: `handle` is live and `pam_strerror` never takes ownership.
    let text = unsafe { (api.strerror)(handle, code) };
    if text.is_null() {
        return code_name(code).to_string();
    }
    // SAFETY: PAM promises a NUL-terminated string valid for the handle.
    unsafe { CStr::from_ptr(text) }
        .to_string_lossy()
        .into_owned()
}

fn environment(api: &Api, handle: Handle) -> Vec<(String, String)> {
    // SAFETY: `pam_getenvlist` returns a null-terminated array of malloc'd
    // strings owned by the caller. Every element and the array are freed below.
    let list = unsafe { (api.getenvlist)(handle) };
    if list.is_null() {
        return Vec::new();
    }
    let mut pairs = Vec::new();
    let mut index = 0usize;
    loop {
        let item = unsafe { *list.add(index) };
        if item.is_null() {
            break;
        }
        let text = unsafe { CStr::from_ptr(item) }
            .to_string_lossy()
            .into_owned();
        pairs.push(match text.split_once('=') {
            Some((key, value)) => (key.to_string(), value.to_string()),
            None => (text, String::new()),
        });
        unsafe { libc::free(item as *mut c_void) };
        index += 1;
    }
    unsafe { libc::free(list as *mut c_void) };
    pairs
}

fn register(live: Live) -> Result<u32, Error> {
    SESSIONS.with(|sessions| {
        let mut sessions = sessions.borrow_mut();
        let id = sessions.next;
        sessions.next = sessions.next.checked_add(1).ok_or(Error::Exhausted)?;
        sessions.live.insert(id, live);
        Ok(id)
    })
}

unsafe extern "C" fn converse(
    num_msg: c_int,
    msg: *const *const Message,
    resp: *mut *mut Response,
    appdata: *mut c_void,
) -> c_int {
    if num_msg <= 0 || msg.is_null() || resp.is_null() {
        return PAM_CONV_ERR;
    }
    let answers = appdata as *const Answers<'_>;
    if answers.is_null() {
        return PAM_CONV_ERR;
    }
    // SAFETY: checked non-null above; the caller owns it for the whole call.
    let answers = unsafe { &*answers };
    let count = num_msg as usize;
    // SAFETY: one zeroed `pam_response` per message, freed by PAM or below.
    let responses = unsafe { libc::calloc(count, size_of::<Response>()) } as *mut Response;
    if responses.is_null() {
        return PAM_BUF_ERR;
    }
    for index in 0..count {
        // SAFETY: PAM passes `num_msg` message pointers.
        let message = unsafe { *msg.add(index) };
        if message.is_null() {
            unsafe { free_responses(responses, count) };
            return PAM_CONV_ERR;
        }
        let style = unsafe { (*message).style };
        let answer = match style {
            PAM_PROMPT_ECHO_OFF => answers.password.map(Secret::as_ptr),
            PAM_PROMPT_ECHO_ON => Some(answers.user.as_ptr()),
            PAM_ERROR_MSG | PAM_TEXT_INFO => {
                continue;
            }
            _ => {
                unsafe { free_responses(responses, count) };
                return PAM_CONV_ERR;
            }
        };
        let Some(answer) = answer else {
            unsafe { free_responses(responses, count) };
            return PAM_CONV_ERR;
        };
        // SAFETY: duplicated into the C allocator because PAM frees it.
        let copy = unsafe { libc::strdup(answer) };
        if copy.is_null() {
            unsafe { free_responses(responses, count) };
            return PAM_BUF_ERR;
        }
        unsafe { (*responses.add(index)).resp = copy };
    }
    unsafe { *resp = responses };
    PAM_SUCCESS
}

unsafe fn free_responses(responses: *mut Response, count: usize) {
    for index in 0..count {
        // SAFETY: the array holds `count` initialised entries.
        let response = unsafe { &mut *responses.add(index) };
        if !response.resp.is_null() {
            unsafe { libc::free(response.resp as *mut c_void) };
            response.resp = ptr::null_mut();
        }
    }
    unsafe { libc::free(responses as *mut c_void) };
}

fn open() -> Result<Api, Error> {
    let mut detail = String::from("no libpam candidate could be opened");
    for name in LIBRARY_NAMES {
        // SAFETY: dlopen semantics; the library stays open for the Api's life.
        match unsafe { Library::new(name) } {
            Ok(library) => return bind(library),
            Err(error) => detail = format!("{name}: {error}"),
        }
    }
    Err(Error::Unavailable { detail })
}

fn bind(library: Library) -> Result<Api, Error> {
    Ok(Api {
        start: resolve(&library, "pam_start")?,
        end: resolve(&library, "pam_end")?,
        set_item: resolve(&library, "pam_set_item")?,
        authenticate: resolve(&library, "pam_authenticate")?,
        acct_mgmt: resolve(&library, "pam_acct_mgmt")?,
        setcred: resolve(&library, "pam_setcred")?,
        open_session: resolve(&library, "pam_open_session")?,
        close_session: resolve(&library, "pam_close_session")?,
        getenvlist: resolve(&library, "pam_getenvlist")?,
        strerror: resolve(&library, "pam_strerror")?,
        _library: library,
    })
}

fn resolve<F: Copy>(library: &Library, name: &'static str) -> Result<F, Error> {
    // SAFETY: `F` is the C prototype documented above for `name`; the library
    // stays loaded for as long as the copied pointer is stored in `Api`.
    let symbol: libloading::Symbol<'_, F> =
        unsafe { library.get(name.as_bytes()) }.map_err(|_| Error::Missing { name })?;
    Ok(*symbol)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prompt(style: c_int) -> Message {
        Message {
            style,
            text: b"Password: \0".as_ptr() as *const c_char,
        }
    }

    fn ask(style: c_int, answers: &Answers<'_>) -> (c_int, *mut Response) {
        let message = prompt(style);
        let pointers = [&message as *const Message];
        let mut response: *mut Response = ptr::null_mut();
        let code = unsafe {
            converse(
                1,
                pointers.as_ptr(),
                &mut response,
                answers as *const Answers<'_> as *mut c_void,
            )
        };
        (code, response)
    }

    #[test]
    fn a_password_prompt_is_answered_from_the_secret() {
        let user = CString::new("user1").expect("user");
        let secret = Secret::new("hunter2");
        let answers = Answers {
            user: user.as_c_str(),
            password: Some(&secret),
        };
        let (code, response) = ask(PAM_PROMPT_ECHO_OFF, &answers);
        assert_eq!(code, PAM_SUCCESS);
        let text = unsafe { CStr::from_ptr((*response).resp) };
        assert_eq!(text.to_bytes(), b"hunter2");
        unsafe { free_responses(response, 1) };
    }

    #[test]
    fn a_username_prompt_is_answered_from_the_user() {
        let user = CString::new("user1").expect("user");
        let answers = Answers {
            user: user.as_c_str(),
            password: None,
        };
        let (code, response) = ask(PAM_PROMPT_ECHO_ON, &answers);
        assert_eq!(code, PAM_SUCCESS);
        let text = unsafe { CStr::from_ptr((*response).resp) };
        assert_eq!(text.to_bytes(), b"user1");
        unsafe { free_responses(response, 1) };
    }

    #[test]
    fn informational_messages_need_no_response() {
        let user = CString::new("user1").expect("user");
        let answers = Answers {
            user: user.as_c_str(),
            password: None,
        };
        let (code, response) = ask(PAM_TEXT_INFO, &answers);
        assert_eq!(code, PAM_SUCCESS);
        assert!(unsafe { (*response).resp.is_null() });
        unsafe { free_responses(response, 1) };
    }

    #[test]
    fn a_prompt_without_a_secret_is_refused() {
        let user = CString::new("user1").expect("user");
        let answers = Answers {
            user: user.as_c_str(),
            password: None,
        };
        let (code, response) = ask(PAM_PROMPT_ECHO_OFF, &answers);
        assert_eq!(code, PAM_CONV_ERR);
        assert!(response.is_null());
    }

    #[test]
    fn an_unknown_style_is_refused() {
        let user = CString::new("user1").expect("user");
        let secret = Secret::new("hunter2");
        let answers = Answers {
            user: user.as_c_str(),
            password: Some(&secret),
        };
        let (code, response) = ask(99, &answers);
        assert_eq!(code, PAM_CONV_ERR);
        assert!(response.is_null());
    }

    #[test]
    fn an_empty_conversation_is_refused() {
        let user = CString::new("user1").expect("user");
        let answers = Answers {
            user: user.as_c_str(),
            password: None,
        };
        let message = prompt(PAM_PROMPT_ECHO_OFF);
        let pointers = [&message as *const Message];
        let mut response: *mut Response = ptr::null_mut();
        let code = unsafe {
            converse(
                0,
                pointers.as_ptr(),
                &mut response,
                &answers as *const Answers<'_> as *mut c_void,
            )
        };
        assert_eq!(code, PAM_CONV_ERR);
    }
}
