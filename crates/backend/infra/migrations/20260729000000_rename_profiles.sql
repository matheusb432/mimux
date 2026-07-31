ALTER TABLE tab_profile RENAME TO profile;
ALTER TABLE profile RENAME COLUMN tab_profile_id TO profile_id;

ALTER TABLE tab_profile_state RENAME TO profile_state;
ALTER TABLE profile_state RENAME COLUMN tab_profile_state_id TO profile_state_id;
ALTER TABLE profile_state RENAME COLUMN tab_profile_id_active TO active_profile_id;

ALTER TABLE tab_profile_tab RENAME TO profile_project;
ALTER TABLE profile_project RENAME COLUMN tab_profile_tab_id TO profile_project_id;
ALTER TABLE profile_project RENAME COLUMN tab_profile_id TO profile_id;
ALTER TABLE profile_project RENAME COLUMN session_name TO project_session_name;
