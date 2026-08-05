ALTER TABLE profile_project
ADD COLUMN appearance_icon TEXT NOT NULL DEFAULT 'folder-git-2'
CHECK (
    appearance_icon IN (
        'folder-git-2',
        'git-branch',
        'code-2',
        'braces',
        'file-code-2',
        'box',
        'package',
        'container',
        'database',
        'server',
        'cloud',
        'globe-2',
        'cpu',
        'terminal',
        'bug',
        'flask',
        'rocket',
        'wrench',
        'settings-2',
        'layers-3',
        'workflow',
        'cable',
        'app-window',
        'chart'
    )
);

ALTER TABLE profile_project
ADD COLUMN appearance_color TEXT NOT NULL DEFAULT 'orange'
CHECK (
    appearance_color IN (
        'orange',
        'pink',
        'red',
        'amber',
        'lime',
        'green',
        'teal',
        'cyan',
        'blue',
        'violet'
    )
);
