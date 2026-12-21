# Tabs and profiles

Each tab shows one session, a terminal that tmux or herdr-core keeps running whether or not a tab shows it. The row holds the tabs of one profile, a named group of projects, and your phone and other clients open the same ones: open, close, or reorder a tab in one place and the others follow.

## Sessions and profiles

The first launch uses the server's active profile, and the window remembers your choice afterwards.
Click the profile's name in the header to switch. The list shows each profile's icon, projects, and open tabs. From there, **Edit projects…** changes which projects belong to a profile, and **Edit profile…** and **New profile…** open the [editor](catalog-editor.md).
Sessions that belong to both the old and the new profile keep their tabs. If someone deletes the profile you use, the window moves to the server's active one, or else the first.

Tabs of one project sit together over a shared underline in the project's color, and the active tab glows in that color.
What a tab shows depends on the project's **Tabs show** setting: its icon with the session's or project's name, the name alone, or the icon alone. The **Tab title** setting, shared by every client, decides whether the running program's title appears as well. When space runs out the title goes first, then the host mark, then the end of the name, and at last the row scrolls.

### Marks on a tab

A tab carries one mark for whatever in its session most needs you:

| Mark | Meaning |
| -- | -- |
| Amber spark, with the tab tinted amber | A Claude Code agent waits for your answer |
| Red spark, with the tab tinted red | An agent's turn failed |
| Green check | An agent finished its turn while nobody looked at the session |
| Dot | In a session without agents, a program rang the bell or asked for attention |

Agents that are working leave no mark. The tab's tooltip names the agent.

Other signs:

- A small square with one or two letters after the name marks a session on another computer. It turns into a dashed outline while that computer does not answer.
- A pencil and `scratch` on a dark pill, with an amber frame around the terminal, mean the tab shows the session's scratch, a second terminal for side work. Alt+w switches between the two on herdr-core sessions.
- When another computer goes to sleep or shuts down, its tabs fold into one chip at the end of the row, with their count. Click the chip to [list them](palette.md#other-computers). They return to their places when the computer answers. The tab you are looking at stays.

If a phone or another window sets the size of a shared herdr-core session larger than this window, the text shrinks to fit and returns to your size when there is room.

## Switching and moving tabs

Click a tab, press Ctrl+Tab or Ctrl+Shift+Tab, press Alt+1 to Alt+8 for a position or Alt+9 for the last tab, or swipe sideways on a touchpad. These count only the tabs the row shows.

Drag a tab to reorder it. While the pointer stays among its own project's tabs, only that tab moves. Drag past them and the whole project moves among the other projects. Letting go saves the order for every client, and Esc puts everything back.
Ctrl+Shift+Page Up and Ctrl+Shift+Page Down move the active tab within its project.
Tabs without a project and the Settings tab stay where they are. If another client reordered the tabs meanwhile, the row returns to the server's order and says why.

## The tab menu

Right-click a tab for these items, shown when they apply:

- **Reopen** or **Retry now**, for a stopped or disconnected tab.
- **New session in ‹project›**, which starts the project's next numbered session on the same computer, in a tab beside this one.
- **Edit project…**, which opens the [editor](catalog-editor.md).
- **Close tab**.
- **Kill session**, which ends the session and its programs. It asks once more before it does.
- **Show in Agents panel** and **Pin to top**, for each agent in the session.

## Closing tabs and the window

Closing a tab removes it on every client and keeps the session running. Use its close button, a middle click, or Ctrl+Shift+W. To end the session, choose **Kill session** in the tab's menu or press Ctrl+K in the [palette](palette.md).
Closing the window keeps every tab and session.

When a session ends or detaches, its tab stays, says why, and offers **Reopen**, which attaches the session again or starts it anew if it is gone.
When a tab loses its connection it reconnects by itself, and **Retry now** tries at once. While either card shows, Enter presses its button.

A tab on another computer that does not answer says why, and how long it has been asleep or off when that is known. It reconnects once the computer answers. Where Mimux [can wake that computer](../waking-computers.md#wake-a-computer), the card offers **Wake**. For a project's tab it also offers the same project on this computer.
In the session window, such a tab disconnects after it has been hidden for about 30 seconds, to save network traffic. It returns with the program's current screen and without the earlier scrollback.
A hidden tab leaves the session's size to whichever client shows it.

If the Mimux server itself stops answering, see [When the server does not answer](launch.md#when-the-server-does-not-answer).
