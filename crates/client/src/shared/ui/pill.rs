use leptos::prelude::*;

/// Color tone for a [`Pill`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tone {
    /// Live / running — accent-tinted.
    Accent,
    /// Inactive / secondary — muted grey.
    #[default]
    Muted,
}

/// Small status badge.
#[component]
pub fn Pill(#[prop(into)] label: String, #[prop(optional)] tone: Tone) -> impl IntoView {
    // Literal-per-branch so Tailwind's literal scanner sees each full class run.
    let tone_class = match tone {
        Tone::Accent => "text-accent bg-[rgba(52,211,153,0.13)]",
        Tone::Muted => "text-faint bg-[rgba(100,116,139,0.16)]",
    };
    view! {
        <span class=format!(
            "text-[9.5px] font-bold py-0.5 px-[7px] rounded-[5px] tracking-[0.02em] {tone_class}",
        )>{label}</span>
    }
}
