//! A task's Markdown body as HTML, with any HTML it holds shown as text.

use pulldown_cmark::{Event, Options, Parser, html};

pub(crate) fn task_body_html(body: &str) -> String {
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_GFM;
    let events = Parser::new_ext(body, options).map(|event| match event {
        Event::Html(text) | Event::InlineHtml(text) => Event::Text(text),
        event => event,
    });
    let mut rendered = String::with_capacity(body.len() * 2);
    html::push_html(&mut rendered, events);
    rendered
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_renders_and_html_in_it_shows_as_text() {
        let rendered = task_body_html("# Goal\n\nRun <script>alert(1)</script> `now`");

        assert!(rendered.contains("<h1>Goal</h1>"), "{rendered}");
        assert!(rendered.contains("&lt;script&gt;"), "{rendered}");
        assert!(!rendered.contains("<script>"), "{rendered}");
        assert!(rendered.contains("<code>now</code>"), "{rendered}");
    }
}
