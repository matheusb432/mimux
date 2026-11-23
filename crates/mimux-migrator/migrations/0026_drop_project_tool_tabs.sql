-- A project's tool tabs, its sessions named after its canonical session and `pwf` or `gtl`, gave
-- way to each session's own tool companions, which have no saved tab, so the saved tool tabs go.
-- The deletes touch each project's replicated tab list, which the other box empties the same way
-- when it migrates.
DELETE FROM project_terminal_tab
WHERE EXISTS (
    SELECT 1 FROM project
    WHERE project.project_id = project_terminal_tab.project_id
        AND project_terminal_tab.session_name IN (
            project.mux_session_name || '-pwf',
            project.mux_session_name || '-gtl'
        )
);
