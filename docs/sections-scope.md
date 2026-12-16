# Sections: one list, day sections, or your own headings

Scope for the layout setting. Three choices, in **⋯ → Layout** and in **Settings**:

| Layout | What you see |
|---|---|
| **List** (default) | One list, exactly as before. |
| **Days** | Today, Tomorrow, the next five days by name, then Later. Today is always first; the sections roll over at midnight. |
| **Sections** | Your own headings: add, rename, move up or down, delete. |

## Decisions

**One order for everything.** The order of `tasks` in the file is still the one priority order. A section shows its notes in that order. Switching layout changes nothing in the file except `prefs.layout`, so going back to List shows the list as it was. A drag inside a sectioned layout moves only the dragged note in that order (to sit next to the note it was dropped beside).

**How a note gets its day (Days).**
- A note has an optional `day` (`"2026-12-17"`). No `day`, or a day that has passed, means **Today**: nothing is ever stranded on a past day, and every existing note starts in Today.
- Dragging a note into another day's section sets `day` (Today clears it). Right-click → **Day** does the same without dragging. Dropping on Later files it a week ahead.
- **Overdue** notes always show in Today, whatever their day.
- A **due date** is a deadline, not a plan: "VAT by friday" still shows today with "Due Fri 17:00" and can be dragged to any day.
- **Snoozed** notes stay out of sight in Snoozed, as now, whatever the layout. When a snoozed note comes back, it comes back to **Today** (its `day` is cleared) at the top. **Repeating** notes work through snooze, so they turn up in Today on the day they come round.
- **The count** (tray badge, window title, "N to do", the hourly "N reminders still open") in Days is the number in Today. Filing something under Thursday takes it off today's count until Thursday. In List and Sections it is every open note, as before.
- Empty days are a single quiet line; they open into a drop target while a note is being dragged. An empty Saturday or Sunday (when "Include weekends" is off) and an empty Later are hidden until a drag starts.

**Sections.**
- `prefs.sections` is the ordered list `[{ id, name, collapsed? }]`; a note's `section` is a section id. No `section`, or one that no longer exists, means the **first** section.
- Switching on for the first time makes one section, "To do", holding everything.
- Deleting a section moves its notes to the first section; Undo brings the section and its notes back. The last section can't be deleted.
- Names are unique (ignoring case), up to 40 characters.

**New notes.** The **+** on a section's heading aims the box at that section or day (a small label in the box shows where; ✕ clears it). Otherwise new notes go to Today / the first section.

**Plain English.** In Days, a day with no time files the note under that day, visibly: "ring Sam thursday", "order compost tomorrow", "on fri", "next week". The hint shows "📅 Thursday". With a time ("thursday 3pm", "in 2 hours") it is a timed reminder as before: hidden until then, then back in Today. "by friday" is still a deadline; "every monday" still repeats. In List and Sections nothing changes. A day name that is today's ("friday" typed on a Friday) means next week's.

**Corner view.** The corner stays a short list of what is on now:
- Days: only Today's notes, no headings, and one quiet line "+5 on later days" (click to expand upwards). This is the same picture as List, which is the point of filing things on other days.
- Sections: headings are shown as thin labels only when more than one section has notes (otherwise the notes of different sections would run together); no empty sections, no "Add section".

**Claude.** `add_reminder` and `update_reminder` take an optional `day` ("today", "tomorrow", "thursday", "2026-12-20", "none") and `section` (a name; a new name makes the section). `list_reminders` groups by day or section when that layout is on, and names the layout. They are stored whatever the layout, and the answer says when the layout isn't showing them. Existing arguments and tool names are unchanged.

**Keyboard and search.** Arrows walk the notes in the order shown, across sections. Alt+↑/↓ moves within a section and, at its edge, into the next one. Ctrl+F filters every section and hides the ones with no match. Snoozed and Completed are unchanged and sit below.

## Data model (all additions; older versions ignore them)

```
prefs.layout    "list" | "days" | "custom"        (absent = list)
prefs.sections  [{ "id": "a1b2c3d4", "name": "To do", "collapsed": false }]
task.day        "YYYY-MM-DD"                      (absent = today)
task.section    section id                        (absent = first section)
```

New changes in `core.rs`: `place` (set day or section and put the note before/after another), `section` (add, rename, delete, move, collapse); `add` and `update` accept `day` and `section`. Undo covers sections as well as notes.

## Edge cases

- A file with none of the new fields loads and saves byte-for-byte the same in List layout.
- `day` in the past, or not a date: Today. `section` unknown: first section.
- Day sections which were collapsed are remembered only until the window is unloaded; collapsed custom sections are saved.
- Search disables dragging, as in List.
- Clock changes and midnight: days are calendar dates on this computer; the app redraws and recounts when the date changes.
- A collapsed section can be dropped onto (its heading lights up).
