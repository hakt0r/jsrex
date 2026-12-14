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
