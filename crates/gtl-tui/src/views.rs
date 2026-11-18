#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum View {
    Projects,
    Overview,
    /// Opens above the Overview, which it belongs to.
    Diff,
    Settings,
}

/// The open screens, the shown one last; each appears at most once.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Views(Vec<View>);

impl Views {
    pub fn new(view: View) -> Self {
        Self(vec![view])
    }

    pub fn top(&self) -> View {
        self.0.last().copied().unwrap_or(View::Projects)
    }

    #[cfg(test)]
    pub fn contains(&self, view: View) -> bool {
        self.0.contains(&view)
    }

    /// Whether closing the shown screen reveals another one instead of quitting.
    pub fn has_previous(&self) -> bool {
        self.0.len() > 1
    }

    /// Moves `view` to the top; the Overview returning to the top closes the diff above it.
    pub fn show(&mut self, view: View) {
        self.0
            .retain(|open| *open != view && (view != View::Overview || *open != View::Diff));
        self.0.push(view);
    }

    /// Closes the shown screen and reports whether another one remains.
    pub fn close(&mut self) -> bool {
        self.0.pop();
        !self.0.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn showing_moves_a_screen_to_the_top_and_closing_returns_to_the_previous_one() {
        let mut views = Views::new(View::Overview);
        assert!(!views.has_previous());
        views.show(View::Diff);
        views.show(View::Projects);
        views.show(View::Settings);
        views.show(View::Projects);
        assert_eq!(
            views,
            Views(vec![
                View::Overview,
                View::Diff,
                View::Settings,
                View::Projects
            ])
        );
        assert!(views.close());
        assert_eq!(views.top(), View::Settings);
        assert!(views.close());
        assert_eq!(views.top(), View::Diff);
        assert!(views.close());
        assert_eq!(views.top(), View::Overview);
        assert!(!views.close());
    }

    #[test]
    fn showing_the_overview_closes_the_diff_above_it() {
        let mut views = Views::new(View::Overview);
        views.show(View::Diff);
        views.show(View::Projects);
        views.show(View::Overview);
        assert_eq!(views, Views(vec![View::Projects, View::Overview]));
    }
}
