//! The contents of the demo's sample files.

/// The demo's configuration, which names its machine `machine_name` and nothing else: no other
/// computers, apps, or usage accounts.
pub(super) fn config(machine_name: &str) -> String {
    format!(
        r#"# The Mimux demo's configuration: this computer's name, and no other computers, apps, or usage
# accounts.
[remote]
name = "{machine_name}"
"#
    )
}

/// Start-up files of the sample home, which give the demo's shells a short prompt and say why the
/// sample agents are not in them.
pub(super) const HOME: &[(&str, &str)] = &[
    (
        ".bash_profile",
        r"PS1='\[\e[1;32m\]demo\[\e[0m\]:\[\e[1;34m\]\w\[\e[0m\]\$ '
echo 'The agents in this demo are examples,'
echo 'so none runs here. The shell is real: try ls.'
",
    ),
    (
        ".profile",
        "PS1='demo$ '
echo 'The agents in this demo are examples,'
echo 'so none runs here. The shell is real: try ls.'
",
    ),
];

/// Stands in for `tailscale`, so the demo's server reads nothing of this machine's tailnet.
#[cfg(unix)]
pub(super) const TAILSCALE_STAND_IN: &str = "#!/bin/sh
echo 'The Mimux demo does not use Tailscale.' >&2
exit 1
";

pub(super) const TODO_APP: &[(&str, &str)] = &[
    (
        "README.md",
        r#"# Todo app

A small command-line to-do list.

```sh
cargo run -- add "Water the plants"
cargo run -- list
cargo run -- done 1
```

## Roadmap

- [x] Add and list tasks
- [x] Mark tasks done
- [ ] Due dates
- [ ] Sort by due date
"#,
    ),
    (
        "Cargo.toml",
        r#"[package]
name = "todo-app"
version = "0.1.0"
edition = "2024"

[dependencies]
"#,
    ),
    (
        "src/main.rs",
        r#"mod list;

use list::TodoList;

fn main() {
    let mut list = TodoList::default();
    let mut arguments = std::env::args().skip(1);
    match arguments.next().as_deref() {
        Some("add") => {
            let title = arguments.collect::<Vec<_>>().join(" ");
            let id = list.add(title);
            println!("Added task {id}");
        }
        Some("done") => {
            let id = arguments.next().and_then(|id| id.parse().ok());
            match id.map(|id| list.complete(id)) {
                Some(true) => println!("Done"),
                _ => eprintln!("No such task"),
            }
        }
        _ => {
            for task in list.tasks() {
                let mark = if task.done { "x" } else { " " };
                println!("[{mark}] {} {}", task.id, task.title);
            }
        }
    }
}
"#,
    ),
    (
        "src/list.rs",
        r#"/// One task on the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task {
    pub id: u32,
    pub title: String,
    pub done: bool,
}

/// The tasks, in the order they were added.
#[derive(Debug, Default)]
pub struct TodoList {
    tasks: Vec<Task>,
    next_id: u32,
}

impl TodoList {
    /// Adds a task and returns its ID.
    pub fn add(&mut self, title: String) -> u32 {
        self.next_id += 1;
        self.tasks.push(Task {
            id: self.next_id,
            title,
            done: false,
        });
        self.next_id
    }

    /// Marks a task done, returning whether it exists.
    pub fn complete(&mut self, id: u32) -> bool {
        match self.tasks.iter_mut().find(|task| task.id == id) {
            Some(task) => {
                task.done = true;
                true
            }
            None => false,
        }
    }

    pub fn tasks(&self) -> &[Task] {
        &self.tasks
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn completing_a_task_marks_it_done() {
        let mut list = TodoList::default();
        let id = list.add("Water the plants".to_owned());

        assert!(list.complete(id));
        assert!(list.tasks()[0].done);
    }
}
"#,
    ),
    (".gitignore", "/target\n"),
];

pub(super) const WEBSITE: &[(&str, &str)] = &[
    (
        "README.md",
        r"# Website

The landing page for the todo app: plain HTML and CSS, no build step.

Open `index.html` in a browser to preview it.
",
    ),
    (
        "index.html",
        r#"<!doctype html>
<html lang="en">
  <head>
    <meta charset="utf-8">
    <meta name="viewport" content="width=device-width, initial-scale=1">
    <title>Todo app</title>
    <link rel="stylesheet" href="style.css">
  </head>
  <body>
    <main>
      <h1>Todo app</h1>
      <p>A to-do list that lives in your terminal.</p>
      <a class="button" href="https://example.com/download">Download</a>
    </main>
    <footer>
      <a href="https://example.com/docs">Docs</a>
      <a href="https://example.com/changelog">Changelog</a>
    </footer>
  </body>
</html>
"#,
    ),
    (
        "style.css",
        r"body {
  font-family: system-ui, sans-serif;
  margin: 0;
  min-height: 100vh;
  display: grid;
  grid-template-rows: 1fr auto;
}

main {
  display: grid;
  place-content: center;
  text-align: center;
}

.button {
  padding: 0.75rem 1.5rem;
  border-radius: 999px;
  background: #2f6f4f;
  color: white;
  text-decoration: none;
}

footer {
  display: flex;
  gap: 1rem;
  justify-content: center;
  padding: 1rem;
}
",
    ),
];
