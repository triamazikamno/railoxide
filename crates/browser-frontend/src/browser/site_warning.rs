use gpui_kit::{
    Div, InteractiveElement as _, ParentElement as _,
    component::{Sizable as _, alert::Alert},
    div,
};

/// The warning for a site on the phishing lists of the providers the desktop `names`, or `None`
/// for a site no held list names, which gets no text about lists at all.
pub(super) fn phishing_list_warning(names: &[String]) -> Option<String> {
    let (last, rest) = names.split_last()?;
    let lists = if rest.is_empty() {
        format!("{last} phishing list")
    } else {
        format!("{} and {last} phishing lists", rest.join(", "))
    };
    Some(format!(
        "This site is on the {lists}. Reject the request unless you know the listing is wrong."
    ))
}

/// [`phishing_list_warning`] as the connect prompt shows it. It changes no action.
pub(super) fn phishing_list_alert(names: &[String]) -> Option<Div> {
    phishing_list_warning(names).map(|message| {
        div()
            .debug_selector(|| "connect-phishing-list".to_owned())
            .child(Alert::error("connect-phishing-list", message).small())
    })
}
