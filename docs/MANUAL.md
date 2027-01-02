# Pressman manual

Print manager: your printers, their jobs, and envelopes. It works with CUPS, the printing system.

## The window

![The queue with three printers](images/queue.png)

- The printers are on the left when there is more than one, each with its number of jobs.
- The window opens on a busy printer, else the one that printed last, else the default.
- **Queue** lists the jobs in the order they print. **History** lists what has ended.
- **Pause** and **Resume** stop and start the printer.
- A printing job shows "Page 5 of 12" only when the printer reports it. Otherwise it says "Printing".
- In a narrow window the switch moves above the list, and the printers show as icons.
- In the narrowest, a job's status is under its name, and **Pause** is an icon.
- **View > Settings**, **Keyboard shortcuts** and **Info** open beside the list, or over it when narrow.

### Printer icons

The icon shows the sort of printer:

- Laser, inkjet, photo.
- All-in-one: it also scans.
- Large format: 22 inches or wider.
- Labels or receipts.
- A page with an arrow: it writes a PDF file.
- A plain printer: the server does not tell enough.

A warning or pause sign takes the icon's place.

- **Not responding**: the printer cannot be reached or found.
- **Needs attention**: what the printer reports follows its name.
- Printers with the same name show their location, else their queue name.

### Adding a printer

![Add printer](images/add-printer.png)

- **+ Add printer** above the printers, or **File > Add printer…**.
- Printers on the network or on a cable appear as they are found. One plugged in now appears too.
- Not listed? **Enter address…** takes an IP address or a name.
- A printer that needs a driver from its maker cannot be added here.
- The first printer becomes the default.

### Setup

![Setup](images/setup.png)

**Setup**, beside **Queue** and **History**, shows the chosen printer:

- Name, default printer, paper size, one side or both, color and ink levels.
- Paper type, quality, borderless and paper tray, where the printer offers them.
- These are the settings for every print.
- Choosing a photo paper sets quality to **High**; **Undo** takes it back.
- **Borderless** is gray for a size the printer cannot print to the edge.
- **Print test page**, **More settings in browser** and **Remove…**.
- A stopped printer has **Resume**.
- **Needs a look**: Letter and A4 are mixed up, or the printer is listed twice. The button there fixes it.
- A printer that was off prints what waited once it is back.
- Some changes need an administrator. Others are then saved for you only.

### Jobs

- The buttons on a row hold, release and delete the job.
- **Undo** is offered for 8 seconds after deleting.
- A deleted job that was printing is stopped, and **Undo** starts it over from the first page.
- Drag a waiting job by its handle to reorder it.
- **Print next** (Ctrl+Shift+↑) moves jobs behind the one that is printing.
- Ctrl+↑ and Ctrl+↓ move a job up and down.
- **Move to** in a row's menu or **Edit** sends a job to another printer. **Undo** brings it back.
- A job that failed says **Could not print**, with **Try again**. Info has the reason.
- Home, End, Page Up and Page Down move through a long list.
- Right-click a row for its menu.

### Looking at a document

- **Preview** (Space, or a click on the page picture) shows all pages in Previewer. Again closes it.
- **Open** (Ctrl+O) opens the file in the default program for its type.
- Without [Previewer](https://github.com/kuiperbelt-dev/cosmic-ext-previewer), Preview does what Open does.
- Your own jobs only. Finished jobs while CUPS still has the file.
- PDF, PNG, JPEG, GIF, TIFF and plain text, up to 200 MB.
- Not shown: PostScript, raw files and jobs with several files.

### Several jobs

Ctrl+click or Shift+click selects several jobs. The buttons below the list act on all of them.

![Three jobs selected](images/selected.png)

### History

**History** keeps jobs that finished, failed, were deleted or were moved.

**Print again** sends the job once more. It is offered while CUPS still has the file.

![History](images/finished.png)

### Info

**View > Info** shows the selected job, or the printer with its supply levels, location and address.

**Print test page**, on the printer's page of Info, prints one sheet that shows how the printer is doing.

- On it: color bars (color printers), grays, fine lines and small text, rulers, and tips.
- It fits the paper set for the printer. Small paper and labels get the name, grays and a ruler.
- The ruler is true to size: lay your own on it.
- The frame follows the edges the printer can print to.

![Job info](images/jobinfo.png)

## Envelopes

![Print envelope](images/envelope.png)

**File > Print envelope…**, or right-click Pressman's icon and choose **Print envelope**. **Print envelope** is also
in the app library.

- Type or paste the address in **To**. A name offers addresses from your contacts.
- The picture shows the envelope as it will print.
- The first time, a test sheet shows how envelopes go into that printer.
- **Print** first shows how to put the envelope in; **Print** there sends it.
- **Other slot** changes where envelopes go: the back, the front slot or the paper tray.
- Your contacts are only read.

## The panel applet

To add it: open COSMIC Settings, then Desktop, Panel, Configure panel applets. Click **Add applet**
and add **Pressman**.

![The popup](images/applet.png)

- The icon shows while there are jobs.
- A number counts the jobs. A pause sign means a printer is paused.
- An amber mark means a printer needs attention.
- The bar under the icon shows how far the printing job is.
- The popup holds, releases and deletes jobs, and pauses printers.
- A click on a job's page picture previews it.
- **Open queue** opens the window.
- Escape closes the popup.

## While something prints

With the panel applet added, a small window opens by the panel while your own jobs print.

- It shows each job with its pages, and pauses or deletes it.
- It never takes the keyboard.
- It closes by itself after the last job, or when you close it.
- It stays open when a printer needs you or a job cannot be printed.
- It does not open while a window of Pressman is in use.
- To turn it off: **Settings**, **Show a small window while printing**.

## Notifications

Notifications come from the panel applet, so it has to be in the panel.

- Printer trouble, such as a paper jam, while one of your jobs waits there.
- A tray that runs empty as the last sheet prints is told after 20 seconds, or when another job needs paper.
  Without the document's number of pages (see [Page pictures](#page-pictures)) it is told at once.
- **Could not print**, once for each job of yours that failed.
- **Printing finished**, once for each printer when its jobs are done.
- Clicking a notification opens the queue on that printer.

## Settings

**View > Settings**

![Settings](images/settings.png)

- **Show**: the panel icon while printing, or always.
- **Not in the panel** appears when the applet has not been added. **Add…** opens the panel's applet page.
- **Notify when finished**: the finished notification. Trouble is always told.

## Keys

**View > Keyboard shortcuts** lists them.

## Page pictures

Your own jobs show their first page and number of pages.

- Only PDF, PNG and JPEG files. Others show a file icon.
- CUPS has to still have the file.
- On Ubuntu 24.04 the system may block the protected space the file is read in. Then there is no picture.

## Other people's jobs

- **Other job**: the server does not give you the job's name.
- A server administrator sees the names, but never the page pictures.
- **Not allowed**: the server refused. Pressman does not ask for a password.

## Other print servers

The `CUPS_SERVER` variable chooses a server other than the local one. The connection is not encrypted.

## What it connects to

- Your print server.
- While your own job prints, the printer itself, for the page number. It is told your user name.

## What is kept

- Settings: `~/.config/cosmic-ext-pressman/settings.json`.
- Envelope addresses, and how each printer takes envelopes: `envelope.json` beside it.
- The first start takes these over from the `cosmic-ext-print-queue` folders, which are left as they are.
- `~/.local/state/cosmic-ext-pressman/`: deletions not yet final, and notifications already sent.
  They hold job numbers and printer names, never job titles.
- `$XDG_RUNTIME_DIR/cosmic-ext-pressman/`: copies of documents you look at, readable only by you.
  A copy is named after the job's title. A previewed copy goes when the preview closes.
  An opened one stays, is used again when the job is opened again, and is removed at a later start
  once it is an hour old. No copy is made that would take more than half of the free room there.
  All are gone when you log out.
