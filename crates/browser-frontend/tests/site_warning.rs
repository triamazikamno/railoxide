#![cfg(not(target_family = "wasm"))]

use gpui_kit::{
    AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, TestAppContext,
    VisualTestContext, Window, component::Root, div,
};

#[path = "../src/browser/site_warning.rs"]
mod site_warning;

struct PromptProbe {
    phishing_lists: Vec<String>,
}

impl Render for PromptProbe {
    fn render(&mut self, _: &mut Window, _: &mut Context<'_, Self>) -> impl IntoElement {
        div().children(site_warning::phishing_list_alert(&self.phishing_lists))
    }
}

fn warning(names: &[&str]) -> Option<String> {
    let names: Vec<String> = names.iter().map(|name| (*name).to_owned()).collect();
    site_warning::phishing_list_warning(&names)
}

#[test]
fn warning_names_each_listing_provider() {
    assert_eq!(
        warning(&["MetaMask"]).as_deref(),
        Some(
            "This site is on the MetaMask phishing list. Reject the request unless you know the listing is wrong."
        )
    );
    assert_eq!(
        warning(&["MetaMask", "Example", "ScamSniffer"]).as_deref(),
        Some(
            "This site is on the MetaMask, Example and ScamSniffer phishing lists. Reject the request unless you know the listing is wrong."
        )
    );
}

#[gpui_kit::test]
fn connect_prompt_shows_the_warning_only_when_the_desktop_names_lists(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let mut probe: Option<Entity<PromptProbe>> = None;
    let window = cx.add_window(|window, cx| {
        let view = cx.new(|_| PromptProbe {
            phishing_lists: vec!["MetaMask".to_owned()],
        });
        probe = Some(view.clone());
        Root::new(view, window, cx)
    });
    let probe = probe.unwrap();
    let cx = VisualTestContext::from_window(*window, cx).into_mut();
    cx.refresh().unwrap();
    assert!(cx.debug_bounds("connect-phishing-list").is_some());

    // A prompt without the field, as from an older desktop or for an unlisted site.
    probe.update(cx, |probe, cx| {
        probe.phishing_lists.clear();
        cx.notify();
    });
    cx.refresh().unwrap();
    assert!(cx.debug_bounds("connect-phishing-list").is_none());
}
