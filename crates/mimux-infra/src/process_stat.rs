//! A process's `/proc/<pid>/stat` line, reduced to its name and process groups, and the
//! processes of one group.

/// A process group, named by the pid of its leader.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct ProcessGroupId(u32);

impl ProcessGroupId {
    pub(crate) const fn get(self) -> u32 {
        self.0
    }

    fn from_field(field: &str) -> Option<Self> {
        let group: i64 = field.parse().ok()?;
        u32::try_from(group)
            .ok()
            .filter(|group| *group > 0)
            .map(Self)
    }
}

#[derive(Debug, Eq, PartialEq)]
pub(crate) struct ProcessStat<'line> {
    /// The command name as the OS keeps it, at most 15 bytes.
    pub(crate) name: &'line str,
    pub(crate) group: ProcessGroupId,
    /// The group in the foreground of the process's terminal; none without a terminal.
    pub(crate) terminal_group: Option<ProcessGroupId>,
}

impl<'line> ProcessStat<'line> {
    /// Reads `pid (name) state ppid pgrp session tty_nr tpgid ...`, whose last `)` ends the name
    /// since the name may hold spaces and parentheses.
    pub(crate) fn parse(line: &'line str) -> Option<Self> {
        let (head, fields) = line.rsplit_once(')')?;
        let (_, name) = head.split_once('(')?;
        let mut fields = fields.split_whitespace();
        let group = ProcessGroupId::from_field(fields.nth(2)?)?;
        let terminal_group = ProcessGroupId::from_field(fields.nth(2)?);
        Some(Self {
            name,
            group,
            terminal_group,
        })
    }
}

/// The stat line, whose command name may hold any bytes a process gave itself.
pub(crate) fn read_process_stat(pid: u32) -> Option<String> {
    let bytes = std::fs::read(format!("/proc/{pid}/stat")).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// The names of the processes in `group`, read from `/proc`; a process that ends meanwhile is
/// left out.
pub(crate) fn process_group_names(group: ProcessGroupId) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    entries
        .filter_map(Result::ok)
        .filter_map(|entry| entry.file_name().to_str()?.parse::<u32>().ok())
        .filter_map(read_process_stat)
        .filter_map(|line| {
            let stat = ProcessStat::parse(&line)?;
            (stat.group == group).then(|| stat.name.to_owned())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{ProcessGroupId, ProcessStat};

    #[test]
    fn stat_lines_name_the_process_its_group_and_the_group_leading_its_terminal() {
        assert_eq!(
            ProcessStat::parse("41 (zsh) S 40 41 41 34817 41 4194560 0 0"),
            Some(ProcessStat {
                name: "zsh",
                group: ProcessGroupId(41),
                terminal_group: Some(ProcessGroupId(41)),
            })
        );
        assert_eq!(
            ProcessStat::parse("41 (a) b) (c) S 40 52 41 34817 57 4194560"),
            Some(ProcessStat {
                name: "a) b) (c",
                group: ProcessGroupId(52),
                terminal_group: Some(ProcessGroupId(57)),
            })
        );
        assert_eq!(
            ProcessStat::parse("41 (daemon) S 1 41 41 0 -1 0")
                .unwrap()
                .terminal_group,
            None
        );
        for invalid in [
            "41 (zsh) S 40 41",
            "41 zsh S 40 41 41 0 41",
            "41 (zsh) S 40 x",
        ] {
            assert_eq!(ProcessStat::parse(invalid), None, "{invalid:?}");
        }
    }

    #[test]
    fn a_process_group_lists_the_processes_in_it() {
        let line = super::read_process_stat(std::process::id()).unwrap();
        let stat = ProcessStat::parse(&line).unwrap();

        let names = super::process_group_names(stat.group);

        assert!(names.iter().any(|name| name == stat.name), "{names:?}");
    }
}
