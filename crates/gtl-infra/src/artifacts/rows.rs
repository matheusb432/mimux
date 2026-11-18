use std::{
    collections::BTreeMap,
    fmt::{self, Write as _},
};

use gtl_application::{diffs::FileDiff, ports::ArtifactCurrentReviewComment};
use gtl_models::viewer::DiffDensity;
use gtl_parser::{
    DiffParser, DiffRow, DiffRowKind, SemanticTextChange, SyntaxLanguage, SyntaxTokenClass,
};

use super::{document::Escaped, labels::Labels};

const LINE_PREVIEW_CHARACTERS_MAX: usize = 500;

pub(super) fn render(
    output: &mut String,
    file: &FileDiff,
    density: DiffDensity,
    labels: &Labels,
    comments: &[ArtifactCurrentReviewComment],
) -> fmt::Result {
    let lines = match density {
        DiffDensity::Full => file.full_lines.as_ref().unwrap_or(&file.lines),
        DiffDensity::Compact => &file.lines,
    };
    let parsed = DiffParser::new()
        .with_syntax(SyntaxLanguage::from_path(file.path.as_path()))
        .parse(lines.iter());
    write!(
        output,
        "<div class=\"diff-scroll\" tabindex=\"0\" role=\"region\" aria-label=\"{}\"><table class=\"diff\"><colgroup><col class=\"number\"><col></colgroup><thead><tr><th>{}</th><th>{}</th></tr></thead><tbody>",
        Escaped(&file.path.to_string_lossy()),
        labels.line,
        labels.source
    )?;
    let mut threads = BTreeMap::<usize, Vec<_>>::new();
    for current in comments {
        threads
            .entry(
                current
                    .thread_row
                    .min(parsed.rows().len().saturating_sub(1)),
            )
            .or_default()
            .push(&current.comment);
    }
    for (row_index, row) in parsed.rows().iter().enumerate() {
        render_row(output, row, labels)?;
        if let Some(thread) = threads.remove(&row_index) {
            output.push_str("<tr class=\"review-thread\"><td class=\"number\"></td><td>");
            for comment in thread {
                super::document::render_comment(output, comment, false, labels)?;
            }
            output.push_str("</td></tr>");
        }
    }
    output.push_str("</tbody></table></div>");
    Ok(())
}

fn render_row(output: &mut String, row: &DiffRow, labels: &Labels) -> fmt::Result {
    let class = match row.kind() {
        DiffRowKind::Meta => "meta",
        DiffRowKind::Hunk => "hunk",
        DiffRowKind::Context => "context",
        DiffRowKind::Added => "added",
        DiffRowKind::Removed => "removed",
    };
    if matches!(row.kind(), DiffRowKind::Meta | DiffRowKind::Hunk) {
        write!(
            output,
            "<tr class=\"{class}\"><td class=\"source\" colspan=\"2\">"
        )?;
    } else {
        let (number, label) = if row.kind() == DiffRowKind::Removed {
            (row.old_line_number(), labels.old_line)
        } else {
            (row.new_line_number(), labels.new_line)
        };
        write!(output, "<tr class=\"{class}\">")?;
        if let Some(line) = number {
            let line = line.into_inner();
            write!(
                output,
                "<td class=\"number\" aria-label=\"{label} {line}\">{line}"
            )?;
        } else {
            output.push_str("<td class=\"number\">");
        }
        output.push_str("</td><td class=\"source\">");
    }
    render_source(output, row, labels)?;
    output.push_str("</td></tr>");
    Ok(())
}

fn render_source(output: &mut String, row: &DiffRow, labels: &Labels) -> fmt::Result {
    let text = match row.kind() {
        DiffRowKind::Meta | DiffRowKind::Hunk => row.text(),
        _ => row.body(),
    };
    if let Some((end, _)) = text.char_indices().nth(LINE_PREVIEW_CHARACTERS_MAX) {
        return write!(
            output,
            "<details class=\"long-line\"><summary><code>{}…</code><span class=\"expand-line\">{}</span></summary><code class=\"line-full\">{}</code></details>",
            Escaped(&text[..end]),
            labels.expand_line,
            Escaped(text)
        );
    }
    output.push_str("<code>");
    if row.semantic_spans().is_empty() {
        write!(output, "{}", Escaped(text))?;
    } else {
        for span in row.semantic_spans() {
            let class = span.syntax_class().map(syntax_class);
            let changed = span.change() == SemanticTextChange::Changed;
            let change_class = if changed { " changed" } else { "" };
            if class.is_some() || changed {
                write!(
                    output,
                    "<span class=\"{}{}\">{}</span>",
                    class.unwrap_or_default(),
                    change_class,
                    Escaped(span.text(text))
                )?;
            } else {
                write!(output, "{}", Escaped(span.text(text)))?;
            }
        }
    }
    output.push_str("</code>");
    Ok(())
}

const fn syntax_class(class: SyntaxTokenClass) -> &'static str {
    match class {
        SyntaxTokenClass::Keyword => "keyword",
        SyntaxTokenClass::String => "string",
        SyntaxTokenClass::Comment => "comment",
        SyntaxTokenClass::Type => "type",
        SyntaxTokenClass::Function => "function",
        SyntaxTokenClass::Number => "number-token",
        SyntaxTokenClass::Constant => "constant",
        SyntaxTokenClass::Operator => "operator",
        SyntaxTokenClass::Tag => "tag",
        SyntaxTokenClass::Variable => "variable",
    }
}
