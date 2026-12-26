# Changelog

All notable changes to Circle-ToDo. Dates are given where the release date is known.

## 1.0.0 – 2026-12-26

### Added
- **Levels (Ebenen)**, e.g. *Beruflich* and *Privat*: two highlighted buttons in the menu bar,
  next to the menus. One is always selected; clicking the other switches to it. Each level has
  its own circles, burn-down, history and time tracking.
- Names of the levels in *Settings › Levels*: 1, 2 or 3 levels, each name up to 16 characters.
  A level can only be removed when it has no entries (open or finished).
- **Right-click › Change level** moves a task, with all its subtasks, to another level
  (Ctrl+Z brings it back).
- **File › New database …**: start again with an empty database (all levels, history and
  tracking emptied; levels and settings stay). Only possible right after a backup with nothing
  changed since; the old database is also kept in the *Archiv* folder next to the backups, and
  Ctrl+Z brings everything back.
- **History › Delete history …**: choose day (today), week (since Monday), month (since the 1st)
  or everything, then type the random four-digit number shown. Only the shown level; Ctrl+Z
  brings the tasks back.

### Changed
- Existing tasks are in the first level (*Beruflich*). Older databases and exports are taken
  over automatically.
- In a narrow window the menu bar shortens the ring counters and the undo button.

## 0.15.1 – 2026-12-11

### Changed
- **Burn-down starts again every month:** finished tasks count from the start of the month
  (yearly bars: of the year). On the 1st the green part is back at zero; tasks finished in
  earlier months are no longer shown, only open and overdue tasks carry over. A line under
  the chart title says so.
- The window title (and the menu-bar icon's tooltip) shows the version, e.g. *Circle-ToDo 0.15.1*.

## 0.15.0 – 2026-12-11

### Added
- **Completion note:** the task window has a large note field under the settings and links.
  *Done ✔* (below it, on the right) only works once something is written there. The note and the date the task was finished are
  saved and shown in the history (and as a tooltip under *Completed tasks …*).
- *Done* from the right-click menu or the ✔ of a subtask opens the task with the cursor in
  the note field when it has no note yet.
- **E-mails for the completion:** drag e-mails (e.g. from Outlook) onto the completion note area
  of the task window; they are saved with the task (in the database, backups and exports), can
  be read with a click in the task window and in the history, and removed with × (Ctrl+Z
  brings them back). Other things dropped there become normal links of the task.
- *Save* and *Delete* stay at the bottom of the task window.
- Older databases and exports get the new field automatically (empty note).

## 0.14.0 – 2026-12-07

### Changed
- **Subtasks can have subtasks:** for example a project *Konrad* (anytime) › *Architecture* (weekly)
  › today's concrete step. Drop a subtask into the subtask circle or onto another task like any
  other task. Only loops are refused (a task can't go below one of its own subtasks).
- A subtask's window shows every main task above it (*Konrad › Architecture*, each clickable),
  the links of the top main task and, if it has some, its own subtasks.
- Links always live on the top main task; links dropped on any subtask go there. The colour tag
  of the top main task carries down through all levels.

## 0.13.0 – 2026-12-07

### Added
- **Release packages for Windows, macOS and Linux**, built automatically by GitHub Actions when a
  version tag (`v…`) is pushed: `Circle-ToDo-<version>.dmg` (macOS, Apple silicon),
  `Circle-ToDo-<version>-windows-x64.zip` and `Circle-ToDo-<version>-linux-x64.tar.gz`. The
  release notes are taken from this changelog.
- MIT license.

### Changed
- `readme.md` and `changelog.md` are now in lower case.
- On Windows the app starts without a console window.

### Notes
- Dragging files, links, e-mails and appointments in, dragging tasks out to Outlook and the
  menu-bar icon work on macOS only; everything else works on all three systems.

## 0.12.0 – 2026-12-07

### Added
- **Drag a task into the calendar:** drag a circle out of the app window and let go over
  Outlook: the task opens there as a new appointment with its title, abstract and details,
  **15 minutes for size S, one hour for everything else**, starting at the next quarter hour.
  Set the time in Outlook and save. (The new Outlook for Mac doesn't accept appointments dropped
  from other apps, so the app opens the appointment in Outlook for you; a calendar that does
  accept dropped .ics files gets it directly.) Dropped back on the app, nothing happens.
- **Right-click › Add to the calendar:** the same without dragging.
- The drop log (`~/Library/Logs/Circle-ToDo/ablegen.log`) also records drags out of the app.

## 0.11.0 – 2026-12-03

### Added
- **Make a subtask after the fact:** drag a task directly onto another task's circle (in any
  ring) and it becomes that task's subtask; it stays in its own ring. While dragging, the circle
  it would attach to lights up and the hint says "Subtask of …". Dropped on a subtask, it attaches
  to that subtask's main task. Its colour tag follows the main task, and any links it had move to
  the main task. Only one level: a task that has subtasks itself can't become a subtask.
  Ctrl+Z undoes it.

### Fixed
- While the mouse rests on a task, all circles hold still, so its hover text can be read;
  they move again once the mouse leaves.
- While a task is dragged, the other circles hold still and the dragged circle no longer pushes
  them away, so the task you aim at stays under the pointer.

### Changed
- A task made from a dropped e-mail keeps the mail attached as a link and now also gets its
  content in *Details*: from, to, cc, date, subject, the names of left-out attachments and the
  text. A task made from an appointment gets its time, series, place, organiser, attendees and
  notes there.

## 0.10.0 – 2026-12-03

### Added
- **Subtasks:** today's ring has a dashed *Subtask* circle at the bottom. Drop a weekly, monthly
  or anytime task on it and a subtask for today is made; the original stays where it was.
  (Dropped on the main-task circle at the top it becomes today's main task; anywhere else in the
  ring it moves there, as before.) A subtask takes over the
  title, colour tag, importance and urgency, starts at size S and opens right away for its own
  due time and description. Its colour tag always follows the main task.
- A subtask has no links of its own: its task window shows the main task (click to open it) and
  the main task's links; links dropped on a subtask go to the main task.
- A main task lists its open subtasks with its links (chip *Sub*): click the title to open it,
  ✔ marks it done (then it's only in the history), × deletes it (Ctrl+Z brings it back).
- Circles show a small arrow pointing up next to the size of a subtask, and a small circle with
  an arrow pointing down on a main task that has open subtasks.
- **New task from an e-mail or appointment:** drop one on free space in today's or this week's
  ring (not on a circle) and a task is made there with it linked; an appointment today or later
  this week becomes its due time.
- The right-click menu lists subtasks with the links; a subtask's menu shows its main task and
  the main task's links. Pointing at a subtask or its main task draws a dashed line between them.

### Changed
- The task window always saves when it closes (Esc or ×); the *Cancel* button is gone. A new
  task nothing was typed into is simply dropped. Ctrl+Z takes a save back.

## 0.9.0 – 2026-12-03

### Changed
- **Task window** is now a window of its own on top of the app (the rest is dimmed), sized to fit
  the app window. Wide: texts | time frame, due, importance, urgency, size | links, progress,
  small circle. Narrower windows use two columns or one, and the middle part scrolls; the
  buttons (Save, Cancel, Done, Delete) always stay visible. Long details scroll inside their box.
- The e-mail and appointment views open on top of the task window.

### Added
- **Links on tasks:** drag files, folders or web links onto a circle (or into the task window)
  to link them; they open in their own app. A small chain on the circle shows a task has links.
- **E-mails** (an `.eml` file, or a mail dragged straight out of Outlook for Mac) are saved as a
  local copy and can be read, not edited, in the app (from, to, cc, date, text; attachments are
  left out and only named). *Copy text* and *Open in mail app* are offered.
- **Appointments** dragged out of the calendar (Outlook, or an `.ics` file) are kept as data and
  open in a read-only view: title, weekday, date and time, place, organiser, attendees and notes.
  An occurrence of a series is kept as one single appointment on the day it was dragged from
  (or the day it was dropped). Earlier `.ics` file links are turned into appointments on start.
- Links open from the right-click menu or the new *Links* row of the task window. Up to five links
  are listed right in the right-click menu; with more, they move into a *Links* submenu.
  Each link in the menu has a small chain symbol in front. In the task window each link has a
  clear remove button (×) that stays inside the window. Removing a link can be undone with Ctrl+Z.
- Drop log for troubleshooting: `~/Library/Logs/Circle-ToDo/ablegen.log` (type names and steps only).

## 0.8.0 – 2026-11-30

### Added
- **Time tracking by tag:** under each *Total* (day, week and month) a new *By tag* section
  adds up the time of all tasks that share a small-circle colour, shown with its colour dot and
  legend name, e.g. Tag “Konrad”. When any task in the period has a tag, untagged time is listed
  as *no tag*, so the tag lines add up to the total.

### Notes
- A task's time counts toward the tag it has now; changing a task's tag later moves its earlier
  time to the new tag.

## 0.7.0 – 2026-11-30

### Added
- **T-shirt sizes** per task: daily S–M, weekly S–L, monthly S–XL, anytime S–XXL, shown as a small
  letter at the bottom of each circle.
- **Capacity** settings per ring (how many S tasks fit, one factor per size step). Each ring's
  background fills clockwise with the planned load; above 100 % it continues in light red.
- **Main task** slot at 12 o'clock in the daily, weekly and monthly rings: drag a task in to pin it.
  Tasks from another ring can be linked to a slot (shown as a faint copy with a dashed arrow).
- **View switcher** at the top right: Circles, Burn-down, History, Tracking.
- **History** view: finished tasks, newest first, 10 per page, with *Restore* and *Delete*.
- **View** switches in the *View* menu: main task, ring progress, task progress, capacity fill.
- **Time tracking:** while a task is today's main task, its time is counted in 5-minute steps.
  The *Tracking* view shows totals per day (Mon–Sun), week and month. Tracking data is included in
  backups and exports.

## 0.6.0 – 2026-11-30

### Added
- **Colour filter** in the legend: a funnel per colour shows only circles with that colour
  (several funnels combine as "A or B"); the crossed-out funnel clears all filters.

## 0.5.0 – 2026-11-27

### Added
- **Progress pie** in eighths in the task window, starting at 12 o'clock. The circle loses the
  finished share, which stays as a faint outline.
- First **DMG installer** (`packaging/make-dmg.sh`).

## 0.4.0

### Added
- **Legend** to the right of the rings: every small-circle colour with an editable text
  (up to 32 characters, pencil icon) and the number of open tasks using it.

## 0.3.0

### Added
- **Burn-down** chart (*View › Burn-down*) with daily, weekly, monthly or yearly bars:
  done, open and overdue tasks.
- Selectable **colour for the small circle** of each task.

## 0.2.0

### Changed
- Renamed from "Kreis-ToDo" to **Circle-ToDo**; existing tasks and backups are copied over on first start.

### Added
- README walkthrough with pictures and a 34-second demo video.

## 0.1.0

### Added
- Tasks as floating circles in rings: daily (centre), weekly, monthly, anytime.
  Double-click in a ring creates a task there.
- Task window: title, abstract, details, time frame, importance A/B/C (size),
  urgency A–D (colour: red, yellow, blue, green).
- Growth during work time only (Mon–Fri, 8:00–18:00): daily tasks 5 % per hour, other rates configurable.
- Due times (daily: full hour, weekly: weekday, monthly: calendar day); overdue tasks turn red.
- Time-progress arcs on the day, week and month rings, counting work days only.
- Local SQLite database, daily backup (last five kept), export and import.
- Undo (Ctrl+Z / ⌘Z) for the last five changes.
- Menu-bar icon (Mac) with progress rings and open-task counts.
- German and English interface.
- Mac app package installed into Applications.
