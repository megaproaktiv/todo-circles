# Circle-ToDo

A to-do app where every task is a small circle floating in rings:
**today** in the centre, then **this week**, **this month** and **anytime** on the outside.
Importance sets a circle's size, urgency its colour, and tasks slowly grow
during work time so the ones that wait get harder to ignore.

🎬 **Demo video (34 s):** [docs/circle-todo-demo.mp4](docs/circle-todo-demo.mp4).
It shows tasks floating, a new task being added, a time-lapse of the day, a daily
task dragged into the week, and a task being finished.

![Circle-ToDo in the afternoon](docs/img/03-afternoon.png)

**Version 0.14.0** · what changed in each release: [changelog.md](changelog.md)

**Download:** the latest packages are on the repository's *Releases* page: a `.dmg` for macOS
(Apple silicon), a `.zip` for Windows and a `.tar.gz` for Linux. Dragging files, links, e-mails and
appointments in, dragging tasks out to Outlook and the menu-bar icon are macOS only.

---

## Walkthrough

### 1. Add a task

**Double-click inside a ring.** The ring you click decides the time frame:
the centre circle makes a daily task, the next ring a weekly one, and so on.
The task window opens on top of the app (the rest is dimmed) and always fits the app window:
texts on the left, the settings in the middle, links, progress and colour on the right. In a
smaller app window the columns stack and scroll; *Save*, *Cancel*, *Done* and *Delete* always
stay visible at the bottom. You fill in:

| Field | What it does |
|---|---|
| **Title** | Shown inside the circle |
| **Abstract** | A one-line summary, shown when you hover over the circle |
| **Details** | Everything else, only shown in this window |
| **Time frame** | Daily · Weekly · Monthly · Anytime (switch with the buttons) |
| **Due** | Daily: a full hour. Weekly: a weekday. Monthly: a day from a small calendar (rest of this month, then next month) |
| **Importance A / B / C** | Size of the circle: A is biggest |
| **Urgency A / B / C / D** | Colour: red (A, now) · yellow (B, soon) · blue (C, later) · green (D, no rush) |
| **T-shirt size** | How much work it is: daily S–M, weekly S–L, monthly S–XL, anytime S–XXL (shown as a small letter) |
| **Small circle** | A colour for the small dot inside the circle, your tag (see the legend) |
| **Progress pie** | Click a slice to mark eighths as done; the circle loses that share |
| **Links** | Files, folders, web links, e-mails and appointments dragged onto the window (see 11.) |

Press **Save** (or Ctrl+Enter); closing the window with Esc or × saves too. The new circle joins the others and starts drifting around its ring.

![The task window](docs/img/11-task-window.png)

### 2. Watch tasks grow

Tasks start at their standard size and **grow only during work time**
(Monday to Friday, 8:00–18:00):

* **Daily tasks** grow 5 % per work hour, until their due time, or until 18:00 if they have none.
* **Weekly** tasks grow per workday, **monthly** per work week and **anytime** per month
  (all rates can be changed in *Settings*).
* The orange arcs on the rings show how much of today, this work week and this month has passed.
  A thin ring around a circle counts down to its due time.
* **Once a task is past its due time it turns red**, whatever urgency it had.

| 09:00 | 16:30 (same tasks, after a time-lapse) |
|---|---|
| ![Morning](docs/img/02-morning.png) | ![Afternoon](docs/img/03-afternoon.png) |

![Time-lapse: tasks grow over the day](docs/img/growth.gif)

### 3. Move a task to another time frame

**Drag a circle into another ring.** A daily task dropped into the weekly ring
becomes a weekly task (and its growth starts again from that moment).
You can also open the task and switch the *Time frame* buttons, or right-click it and choose *Move to*.

![Dragging a daily task into the week](docs/img/move-to-week.gif)

![The task is now in the weekly ring](docs/img/04-moved-to-week.png)

### 4. Finish a task

**Click a circle** to open it, write a **completion note** in the large field below the settings
(what was done, where the result is) and press **Done ✔**. Without a note *Done ✔* stays grey.
The note and the date it was finished are saved with the task.
E-mails about the completion (for example the customer's confirmation) can be dragged onto the
note area; they are saved with the task and can be read in the task window and in the *History*.
The circle disappears from the rings; you will find it, with its date and note, in the
*History* and under *Edit › Completed tasks …*, where you can restore it or delete it for good.
Right-click a circle for the same *Done ✔* shortcut, or *Delete*; without a note it opens the
task with the cursor in the note field.

| Open the task, press *Done ✔* | It is gone from the rings |
|---|---|
| ![Finishing a task](docs/img/05-finish.png) | ![Finished](docs/img/06-finished.png) |

### 5. Undo

**Ctrl+Z** (⌘Z on a Mac) brings back the last five changes: deleting, finishing,
moving, editing and importing. The *Undo* button at the top right does the same.

### 6. Burn-down chart

Choose **View › Burn-down** to swap the rings for a bar chart. Each bar shows, at the end of
that period, how many tasks were **done** (green), still **open** (yellow) and **overdue** (red).
Done tasks count from the start of the month (yearly bars: of the year), so the green part
starts again at zero every month.
On the right of the top bar pick the bar size: **Daily**, **Weekly**, **Monthly** or **Yearly**.
Hover over a bar for its numbers; **View › Circles** brings the rings back.

![Weekly burn-down](docs/img/07-burndown.png)

### 7. Tags, legend and filters

The small dot inside each circle is its **tag**. The **legend** right of the rings lists every tag
colour with a text of up to 32 characters (click the pencil to change it, e.g. "Konrad" or a
project name) and how many open tasks use it. Click the **funnel** next to a colour to show only
those circles; several funnels combine as "A or B", the crossed-out funnel clears them all.

![Rings with legend, sizes and main tasks](docs/img/08-circles.png)

### 8. Main task and capacity

Each of the daily, weekly and monthly rings has a dashed **main-task** circle at 12 o'clock.
Drag a task into it to pin it there: that's what you are working on. A task from another ring can
be dropped onto it too; it stays in its own ring and a dashed arrow links it to the slot.

In *Settings* you set how many **S** tasks fit into a day, week and month, and how much bigger
each next size is. The ring's background fills clockwise with the planned work, and the label
shows the load (e.g. "DAILY · 69 %"); above 100 % it continues in light red.

### 9. Time tracking

While a task is **today's main task** (pinned in the daily slot or linked to it), its time is
counted in 5-minute steps. Switch to **Tracking** at the top right to see it per **day**
(Mon–Sun row), **week** and **month**: each task with hours and minutes, the **total**, and below
it the **sum per tag**, for example Tag "Konrad" with all Konrad tasks added up.

![Tracking with sums per tag](docs/img/09-tracking.png)

### 10. History

**History** at the top right lists finished tasks, newest first, ten per page. *Restore* brings a
task back, *Delete* removes it for good (undo with Ctrl+Z).

![History of finished tasks](docs/img/10-history.png)

### 11. Links: files, folders, web pages and e-mails

**Drag something onto a circle** (or into the open task window) to link it to that task:

* **Files, folders, web links** (from the Finder or a browser) open in their own app.
* **E-mails** (a mail dragged out of Outlook for Mac, or an `.eml` file) are saved as a copy
  in the app and open in a read-only view with sender, recipients, date and text.
  Attachments are not kept, only their names.

* An **e-mail or appointment dropped on free space** in today's or this week's ring becomes a
  new task with it linked; its content (sender, date, text, or an appointment's time, place
  and attendees) is copied into *Details*, and an appointment's time becomes the due time.
* **Appointments** dragged out of the calendar are kept as data and open in a read-only view
  with title, date and time, place, organiser and attendees.

Open links from the **right-click menu** (up to five are listed right there, more in a *Links*
submenu) or in the task window's **Links** row; the × removes
one (Ctrl+Z brings it back). A small chain on the circle shows that it has links.

### 12. Into the calendar

**Drag a circle out of the app window and let go over Outlook**: the task opens in Outlook as a
new appointment with its title and details, **15 minutes for size S, one hour for everything
else**, starting at the next quarter hour. Set the time there and save. **Right-click › Add to the
calendar** does the same without dragging.

### 13. Subtasks

Today's ring has a dashed **Subtask** circle at the bottom. **Drop a weekly, monthly or anytime
task on it**: the task stays where it is and a **subtask** for today appears. (Dropped on the
main-task circle at the top it becomes today's main task; anywhere else it simply moves.) It takes over the
title, colour tag, importance and urgency, starts at size S, and opens so you can give it its
own due time and description.

* **Later:** drag any task directly **onto another task's circle** and it becomes that task's
  subtask (it stays in its own ring; its links move to the main task).
* **Several levels:** a subtask can have subtasks too, e.g. project *Konrad* (anytime) ›
  *Architecture* (weekly) › today's step. The window shows the whole chain (click a part to open
  it), the top main task's links and its own subtasks.
* The subtask's window shows its **main task** (click to open it) and the main task's links.
* The main task lists its open subtasks with its links: click to open, **✔** marks it done,
  **×** deletes it (Ctrl+Z brings it back). Done subtasks are in the history.
* Pointing at a subtask or its main task draws a dashed line between them. A subtask shows a
  small arrow pointing up next to its size, a main task with open subtasks a small circle with
  an arrow pointing down.

### 14. Levels: work and private

The two highlighted buttons next to the menus (*Beruflich*, *Privat*) switch between levels.
Each level has its own circles, burn-down, history and tracking; new tasks go into the level
shown. **Right-click a circle › Change level** moves it (with its subtasks) to another level.
Names and the number of levels (1 to 3, names up to 16 characters) are set in *Settings*; a
level with entries can't be removed.

To start again from scratch, use **File › New database …** right after a backup (*File › Create
backup now*), before changing anything else. The old database is kept in the *Archiv* folder.

In the *History*, **Delete history …** removes the finished tasks of today, this week, this
month or all of them, after you type the four-digit number shown. Ctrl+Z brings them back.

---

## More

* **Views:** switch at the top right between *Circles*, *Burn-down*, *History* and *Tracking*
  (also in the *View* menu). Under *View* you can also turn the extras on and off:
  main task, ring progress, task progress and capacity fill.

* **Menu-bar icon (Mac):** three small rings show the day, week and month progress.
  Click it to bring the app to the front; right-click it to see how many tasks are open
  today, this week, this month and anytime. Closing the window keeps the app in the menu bar
  (quit with *File › Quit* or ⌘Q).
* **Language:** *Settings › Language*: Deutsch or English.
* **Saving & backups:** everything is saved automatically in a local database
  (`~/Library/Application Support/CircleToDo`). Once a day a backup is made, and the last five are kept.
  *File* has export/import (JSON or database file) and *Restore from backup*.
  Tracked time is part of backups and exports.

## For developers

* Build and run: `cargo run --release` (Rust, eframe/egui).
* Release packages: a new version tag (`v0.13.0`) sent to GitHub starts the
  GitHub Actions workflow `.github/workflows/release.yml`, which builds macOS, Windows and Linux
  packages and publishes them as a release with the notes from `changelog.md`.
* Local Mac release: `packaging/make-dmg.sh --install` builds `dist/Circle-ToDo-<version>.dmg` and installs
  the app from it into Applications.
* Mac app: `packaging/make-mac-app.sh` builds `dist/Circle-ToDo.app` and copies it into Applications
  (`--no-install` to only build it).
* Demo video, clips and README pictures: `packaging/make-demo-video.sh` (needs `ffmpeg`).
  It runs the app with `--record`, a scripted walkthrough with example data on a virtual clock;
  your own tasks are never touched.
* Test picture: `circle-todo --screenshot shot.png`.
