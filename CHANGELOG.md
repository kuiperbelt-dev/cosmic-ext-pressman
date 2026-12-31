# Pressman changelog

## 0.2.0 (2026-12-31)

- Progress bars glide from page to page instead of jumping.
- Problems are written to the system log.
- Buttons and spacing follow the density set in COSMIC.
- While something of yours prints, a small window by the panel shows how far it is, with pause and
  delete, says when it is done and closes itself. It never takes the keyboard. It can be turned
  off in Settings.
- The progress bar keeps moving while a job prints and its pages cannot be counted.
- "Print envelope" is in the app launcher, with an icon of its own.
- Print Queue is now called Pressman. Your settings, the panel applet, dock pins, keyboard
  shortcuts and envelope addresses stay.
- The window opens on the printer that is busy, or else on the one that printed last.
- The "Finished" list is now called "History".
- Print an envelope, from File or from the app's icon: type or paste the address, see it as it
  will come out, and print. A first test sheet shows how to put envelopes into each printer.
- Before an envelope is sent, a picture shows how to put it in: which side, which way round, in
  the back feed, the front slot or the paper tray.
- On an envelope, type a name in To and pick the person's address from your contacts.
- The "Contacts" button by To lists everybody with a postal address, with a search.
- Add a printer: printers on the network or on a cable are found as you open
  "+ Add printer", and one can be added by its address.
- A new Setup page for each printer: its name, the default printer, paper, one side or both,
  color, ink levels, a test page and Remove.
- The test page is Pressman's own: the printer's name, connection and paper, color bars, grays,
  fine lines, rulers in inches and centimeters, and what to do if something looks wrong. It is
  one sheet of the paper set for the printer.
- Setup also has paper type, quality, borderless printing and the paper tray, where the printer
  offers them.
- A printer added here shows up once in other programs' print dialogs.
- A printer set to the wrong paper, or listed twice, says "Needs a look" and can be put right
  with one button.
- A printer added here tries again when it comes back, without "Resume", and the first one
  becomes the default.
- A stopped printer has "Resume" on its Setup page too.
- A printer that came by itself from the network keeps its paper, sides and color after a restart.
- A printer added by its IP address is found again when the router gives it a new one, if it
  announces itself.
- A USB printer plugged in while you look appears in the list.
- Pressman no longer opens a separate printer settings program.
- Printers show a picture of what they are made of: scanner, paper tray, inks and so on.
- A stopped printer that is unplugged or cannot be found says "Not connected", not "Paused".
- A printer entry whose USB address is another printer's says "Needs a look", with a button to
  add that printer.

## 0.1.2 (2026-12-28)

- A new application ID and icon color. Settings, the panel applet and dock pins stay.
- Escape no longer closes the window.
- Settings, keyboard shortcuts and About open beside the list when the window has room, over it when not.
- The window can be made as narrow as 440.
- Keyboard shortcuts are shown in groups.
- File ends with "Quit" (Ctrl+Q).
- The empty pages, the printer list and the panel popup look like the rest of COSMIC.
- Corners follow the desktop's corner style.
- PDF jobs without a picture no longer show a colored icon.
- About has a link to send feedback.
- A printer that cannot be reached or found says "Not responding", and you get a notification.
- A job that could not be printed is announced, marks the panel icon, and no longer silences "Printing finished".
- Such a job says "Could not print", has "Try again", and Info gives the reason.
- After a delete the next job is selected, and Undo selects what came back.
- Holding Delete deletes one job, and a double click on the popup's trash button no longer undoes itself.
- The keyboard stays on the same job when a job above it leaves the list.
- Settings says when the panel icon is not in the panel, with "Add…" to add it.
- "Move to" sends a job to another printer, with Undo.
- A printer that needs attention says why.
- The panel popup names the same trouble on a job as the window does.
- The printer settings button stays when the program is missing, and says what to install.
- The menus have Pause printer, Queue, Finished, Next printer and Print again; Ctrl+1 and Ctrl+2 switch lists.
- Printers with the same name show their location or queue name. Info has Location and Address.
- The empty page says "Add printer…"; everywhere else it is "Add or remove printers…".
- A job with no known page count shows no progress bar.
- A refused pause or resume says that only an administrator can do it, in the panel popup too.
- Move up and down are now Ctrl+↑ and Ctrl+↓, and Print next is Ctrl+Shift+↑.
- Home, End, Page Up and Page Down work in the list, and the keyboard scrolls it.
- A finished job in a narrow window has its state and time on one line.
- Messages in plain words.

## 0.1.1 (2026-12-26)

- A new icon that matches the other apps.
- Double-clicking an entry in a menu no longer closes the app.

## 0.1.0 (2026-12-26)

- A window with each printer's queue: progress, hold and release, delete with Undo, reorder, pause and resume.
- Page numbers of a printing job are the printer's own; a printer that gives none shows just "Printing".
- Finished jobs with "Print again", job and printer details with supply levels.
- A picture of the first page of your own jobs, and their number of pages.
- Preview or open the document of your own jobs, waiting or finished.
- A panel applet with each printer's jobs.
- Icons that show the sort of printer: laser, inkjet, photo, all-in-one, large format, labels, PDF.
- Printer settings from the File menu, under the printer list, with one printer beside its name, and from the applet.
- "Print test page" among a printer's details.
- Fits a narrow window.
- Notifications for printer trouble and finished printing.
