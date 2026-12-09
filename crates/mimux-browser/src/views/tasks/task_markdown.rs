//! A task's Markdown body as HTML, with any HTML it holds shown as text.
//!
//! A task body has no location of its own, so its links and images follow only the web schemes
//! the shared Markdown rules allow; any other link or image shows only its text.

use mimux_models::file_preview::markdown::{MarkdownImageSource, MarkdownLink};
use pulldown_cmark::{Event, LinkType, Options, Parser, Tag, TagEnd, html};

pub(crate) fn task_body_html(body: &str) -> String {
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_GFM;
    // Whether each open link or image kept its element, so its end tag goes or stays with it.
    let mut kept_destinations = Vec::new();
    let events = Parser::new_ext(body, options).filter_map(|event| match event {
        Event::Html(text) | Event::InlineHtml(text) => Some(Event::Text(text)),
        Event::Start(Tag::Link {
            link_type,
            dest_url,
            title,
            id,
        }) => {
            let url = if link_type == LinkType::Email {
                MarkdownLink::parse_email(&dest_url)
            } else {
                MarkdownLink::parse_web(&dest_url)
            };
            kept_destinations.push(url.is_some());
            url.map(|url| {
                Event::Start(Tag::Link {
                    link_type: LinkType::Inline,
                    dest_url: String::from(url).into(),
                    title,
                    id,
                })
            })
        }
        Event::Start(Tag::Image {
            dest_url,
            title,
            id,
            ..
        }) => {
            let url = MarkdownImageSource::parse_web(&dest_url);
            kept_destinations.push(url.is_some());
            url.map(|url| {
                Event::Start(Tag::Image {
                    link_type: LinkType::Inline,
                    dest_url: String::from(url).into(),
                    title,
                    id,
                })
            })
        }
        Event::End(TagEnd::Link | TagEnd::Image) => {
            kept_destinations.pop().unwrap_or(true).then_some(event)
        }
        event => Some(event),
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

    #[test]
    fn script_links_and_images_show_only_their_text() {
        let rendered = task_body_html(
            "[steal](javascript:alert(1)) [case](JaVaScRiPt:alert(1)) <javascript:alert(1)> \
             [reference][script] [local](docs/setup.md) [section](#setup) \
             ![inline](data:image/png;base64,AA==)\n\n[script]: javascript:alert(1)\n",
        );

        assert_eq!(
            rendered,
            "<p>steal case javascript:alert(1) reference local section inline</p>\n"
        );
    }

    #[test]
    fn web_links_and_images_keep_their_elements() {
        let rendered = task_body_html(
            "[web](https://x.dev/a) <me@x.dev> [![badge](https://x.dev/b.svg)](https://x.dev)\n",
        );

        assert_eq!(
            rendered,
            "<p><a href=\"https://x.dev/a\">web</a> <a href=\"mailto:me@x.dev\">me@x.dev</a> \
             <a href=\"https://x.dev/\"><img src=\"https://x.dev/b.svg\" alt=\"badge\" /></a></p>\n"
        );
    }
}
