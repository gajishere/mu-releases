---
name: mu-design
description: Design, build, redesign, restyle, polish, critique or animate anything with an interface, such as websites, landing pages, portfolios, shops, dashboards, admin and app screens, forms and components. Use whenever the user wants a page or screen made or improved, asks for it bolder, quieter, simpler, livelier or better on a phone, or says it looks ugly, plain, generic, "AI-made" or "off", even if they never mention design. Not for video, slides, or charts on their own.
metadata:
  version: "1.0"
---

# Mu Design

Several passes, each by a different agent. In our tests, long design rules did not beat plain good judgement, but a second pass by someone who had not built the page did. So this file says how to work, not what a page should look like.

## The user's taste

What this user likes is kept in the file `mu-design-taste.md` in Mu's config folder. Mu's instructions name its full path; if they name none, skip this section.

- **Read it before step 0.** If it doesn't exist yet, there is nothing to know so far.
- **Add to it when the user picks a look or judges a finished page:** one line with the date, what they said in their own words, and on which kind of page. Start the file if it is missing. Write down only what the user said, never your own guess.
- **Hand on only the lines that fit the job,** and only to the builder (step 1) and the big moment (step 3). Their texts have a place in brackets for it; leave the bracket out when nothing fits. The second pass and the fault hunt get none of it, because they work better with fresh eyes.
- **What the user asks for now outweighs the file.** People change their minds, and one page is not like another.

## Which job

- **A new page, or a complete redesign:** steps 1 to 5, with step 0 first when the look matters. A redesign keeps every fact and function of the old page.
- **An existing page that should get better:** steps 2 to 5, with the user's wishes added to the text in step 2.
- **One small change:** make it, look at it once, done.
- **A critique:** look at the page, moving and on a phone, and report what you see, worst first. Change nothing.

Step 3, the big moment, is only for public pages that matter. Work tools and small jobs go without it.

## Time

Quality first: a page that is worth it may take a while. But nobody likes waiting for nothing, and in our tests much of the time went into one agent waiting for another, or looking at unchanged screens again. So:

- **Start each step as soon as it can start:** on a new page the builder starts (step 1), the big moment (step 3) as soon as the first screen is committed, the second pass (step 2) as soon as the whole page is, and the hunter, who looks for faults in the rest of the page (step 4), after the second pass. The big moment is hunted through in its own copy as soon as it is finished, and joining it to the page comes last. On an existing page the big moment and the second pass start at once.
- **Check once, at the right moment:** the builder only makes sure that everything works; the close look comes in step 4.
- **Pictures from an image tool:** order all of them at once, as early as possible, and go on working while they are made.
- **Never save on the work itself:** the big moment gets all the time it needs.

Put this at the end of every text you hand over. In all these texts, fill in the brackets yourself; [this folder] is the folder of this skill, with its full path:

> Work without waiting: while you build, look only at the part you just changed, at one width (`WIDTH=1440 ONLY="[selector]" node [this folder]/scripts/shots.mjs [page] [output folder]` does that). Take the pictures of several states and widths in one run of one script and look at them together. Let long scripts run in the background while you do something else, look whether they have finished whenever a piece of work is done, and go on the moment they have, instead of sleeping for a fixed time. Go over your own part at all widths once, when it is finished (the whole page, if all of it is yours), and afterwards look again only at what you corrected. There is no time limit: don't stop before it is really good.

### In Mu: one list

When the session instructions explain `after` for `mu_delegate`, hand over the whole page as ONE list and let Mu start each task at its moment. Use no marker files. The role names are those of the setup, a role for visual work first if there is one:

```json
[
  {"id": "build", "role": "Visual Worker", "max_minutes": 60, "task": "text of step 1"},
  {"id": "moment", "role": "Visual Worker", "after": ["build:first-screen"], "max_minutes": 90, "task": "text of step 3"},
  {"id": "second", "role": "Visual Worker", "after": ["build"], "max_minutes": 40, "task": "text of step 2"},
  {"id": "hunt", "role": "Visual Worker", "after": ["second"], "max_minutes": 60, "task": "text of step 4, for the rest of the page"},
  {"id": "hunt-moment", "role": "Visual Worker", "after": ["moment"], "max_minutes": 45, "task": "text of step 4, for the big moment"},
  {"id": "join", "role": "Visual Worker", "after": ["hunt", "hunt-moment"], "max_minutes": 30, "task": "text for joining, end of step 3"}
]
```

- **Fix the places beforehand:** a list is sent before anything exists. So decide the folders first and write their full paths into every text: one for the big moment's own copy, where `moment` and `hunt-moment` work, and one for the page, where all others work. Commits aren't known yet: write "the latest commit, see the report you were given". Where Mu gives each task a folder of its own (a worktree), it brings the earlier changes along: then write "the folder you were started in" instead of the paths and of "the builder's copy".
- **Announcing the part:** the text of `build` says to announce `first-screen` with the bare line and without describing the design, because Mu hands on what the builder said up to there.
- **The limits are only an emergency brake,** set well above what such a step usually takes. Don't mention them to the workers as a goal, and raise them for a large page.
- **With three or more workers of that role,** split the hunt for the rest between two hunters, `hunt-top` and `hunt-bottom`, both after `second` and each with its own part, and let `join` wait for `hunt-top`, `hunt-bottom` and `hunt-moment`. With one worker the same list simply runs in a row.
- **For an existing page** leave out `build`; `moment` and `second` then wait for nothing. **Without step 3** leave out `moment`, `join` and `hunt-moment`.
- **If a task fails,** the ones waiting for it do not start. Look at what is there and send the rest of the list again. Leave out the tasks already finished, also from every `after`, and put what they reported into the text of the tasks that needed it.

Mu hands each report to the next task, and the next one should look with fresh eyes. So end the texts of `build`, `moment` and `second` with this:

> End with a report of at most six lines: where the page and the commit are, how to open it, what is unfinished. Nothing about your ideas or reasons.

For `moment` add to the quote: "and which existing parts of the page your moment makes needless". `join` hears only from the tasks it waits for, so tell `hunt-moment` to hand on in its report what `moment` said about needless parts, and where the copy and its latest commit are.

### Without such lists: marker files

Only for places where tasks cannot wait for each other. Start the builder, the big moment, the second pass and the hunter for the rest of the page in one go; each waits for its turn by itself. The builder writes `tmp/first-screen.done` when the first screen is committed and `tmp/build.done` when the whole page is; the big moment waits for the first of them, the second pass for the second. The second pass writes `tmp/second-pass.done`, and the hunter waits for that. When the big moment is finished, start its hunter in the big moment's copy; when all hunters are done, join. The marker files lie in `tmp/`, which git ignores, and are never committed.

Put this at the start of the text of everyone who has to wait:

> Before you do anything else, wait until the file [marker] exists: check for it in a loop with a pause of ten seconds, in the foreground, at most nine minutes per command, and start the command again until it is there. Look at nothing in the meantime. If it is still missing after an hour, stop and report that.

Tell everyone whom others wait for to write the marker themselves, with its full path, and name the full path to those who wait:

> As soon as [the first screen / the whole page / your pass] is committed, create the file [marker] (`touch`), before you do anything else. Someone is waiting for it. If you can't finish, create it all the same and write in it what is missing.

## 0. Pick the look

For a new page or a complete redesign that matters. Skip it for small jobs. When the user is away or wants no questions, do it all the same: choose the mockup yourself, leave their words out of the note, and tell them at the end which one you took and why.

1. **Name the cliché.** Write in one line the page everyone in this trade already has. That one is out.
2. **List seven ideas** from the customers' own world: things, places, prints or habits they know by heart, of at least three different kinds. One line each: the ground and main colours, the materials or kind of picture, and the one detail you would recognise it by. Order them by how much you like them.
3. **Roll the dice** for three different ideas: `node -e "let n=[1,2,3,4,5,6,7];console.log([1,2,3].map(()=>n.splice(Math.random()*n.length|0,1)[0]).join(' '))"`. Left to choose, a model takes its own first idea nearly every time, so pages end up alike. Roll again only for an idea that can't carry the facts or the task, or when the user asks, never because you like another one better. Then take the first number you haven't used.
4. **Make three mockups** of the first screen and the start of the next section, one for each rolled idea: three different worlds, each with its own layout, ground colour and kind of picture (photograph, modelled object, drawing), so that the user has a real choice. Invent the layouts yourself and describe them in words first, because an image tool with a free hand draws a split screen and three cards. In each of them the visitor can already do the main thing: choose a date, start an order, search. Use the real words and prices. Draw them with an image tool (in Mu: the `make_image` action of the `mu-ctl.mjs` that the session instructions name, with `"with":"gemini"` or `"gpt"`; use the plan the user names, and say so when one is used up). Without one, make three quick first screens in HTML.
5. **Show all three** without naming a favourite, ask what they like about the one they pick, and wait. They may mix. Then ask which one leads, and write the note around that one.
6. **Write the layout note,** about 100 words: the idea and its one detail, what leads, what sits where, how the visitor moves through it, what they can do on the first screen, the feel (real or drawn, bright or dark, calm or loud), what the type is like in a few words (for example "a clean, warm sans, large and confident" or "a crisp modern serif, small and quiet"), and the user's own words about their choice. Never ask for lettering that imitates the theme.

The mockups are only for choosing. The builder gets the note and never the picture, so that the page is designed and not copied.

On a work tool the idea lends colour, density and one small detail, not lettering. The layout and the controls stay the ones people already know.

## 1. Build

After step 0 a fresh agent builds, one that has not seen the mockups. Give it the request, the facts, the layout note and the rest of this step as text, not this file, because step 0 speaks of the pictures. Don't mention that pictures exist, and give it a folder without them. The idea shapes the whole page: layout, buttons, pictures, surfaces and every section below the first screen, not only the colours. Everything the note leaves open is the builder's to design.

> Choose typefaces like a very good website of today: well drawn, contemporary, comfortable on a screen, with a character that suits the brand. Don't dress the type up as the theme: no stencil for a crate, no handwriting for something handmade, no typewriter for paper. The theme lives in pictures, materials and movement. Real lettering in a picture (a name painted on a hull, a stamp on a box) may look like what it is. A typeface given by brand or request wins.

The request and the brand win. Beyond them, rely on your own judgement as a designer, read no other design skill, and make the best page you can. A public page may feel alive; a work tool stays calm and clear. [the user's taste, if the taste file says anything that fits this page] Details you had to make up are marked as samples and named at the end; never invent quotes, awards or results for a real client.

Every control works. Look at the page once in a hidden Chrome at 1440 and 390 wide, at rest and moving, and correct what you find; the close look at every state comes later and by someone else. Give colours, lettering and spacing names as CSS variables, so that a new section fits in by itself. Then commit it, so that the next steps can be compared and undone. `scripts/shots.mjs` and `scripts/film.mjs` in this folder take the pictures and films (they need Node 22 or newer and Chrome, Edge or Chromium; if the browser isn't found, set `CHROME_PATH` to its program file), and `scripts/measure.mjs` measures how fast the page opens and how smoothly it scrolls: `node <script> <page> <output folder>`. For `shots.mjs`, `WIDTH=390` before it takes only that size and `ONLY="#section"` only that section.

When step 3 will follow, tell the builder to begin with the first screen: finished in look and function, with the variables and with what the visitor chooses there readable for other scripts, committed after about ten minutes and announced as the part `first-screen` (in Mu) or with the marker file. Then it builds the rest and waits for no one. Someone else adds a section directly below the first screen in the meantime, in files of their own; the builder leaves that place to them.

## 2. Second pass, by someone else

Start a fresh agent that has not seen the building: the Agent tool, or in Mu a `mu_delegate` to the visual worker or worker. Give it this text, with the brackets filled in and nothing else about the design:

> [path] is [what it is and who it is for]. It is good already. Give it a second pass: make it clearly better to look at and to use, as good as you can. Keep its idea, its content, every fact and price, and every function. Use no design skill and read none: rely on your own judgement as a designer. If something is open, decide yourself. Every control works. Check it in a hidden Chrome at 1440, 1024 and 390 wide, at rest and moving, in every state. Take pictures before you change anything, so that you can compare.

Add no list of faults, no guide and no notes on taste, however useful they seem. In our tests, a careful step-by-step guide gave weaker pages than this short text.

When step 3 runs too, add one sentence at the end: "Someone else is adding a new section directly below the first screen at the same time, in files of their own; leave that place to them." It works in the builder's copy, after the builder has finished.

If you can't start another agent, do it yourself: photograph the whole page first and look at the pictures as if someone else had made it.

## 3. The big moment, by someone else again

Two good passes usually give a page that people call great, but not one they tell others about. This step is for that difference. Give it to another fresh agent, which starts when the first screen is committed (on an existing page: together with step 2). Tell it to make a copy of its own (`git clone` or `git worktree add`) from the first screen's commit once the first screen is announced, and to work in that copy; on an existing page it makes the copy at once, from the latest commit. No copy is needed if Mu already gave it a folder of its own (a worktree). Give it the request, the facts, the layout note if there is one, and this text:

> [path] is [what it is and who it is for]. A page of this kind can be great and still be forgotten the next day. Your job is the difference between great and unforgettable. [On a new page: Only the first screen stands so far; the rest is being built from the same note.] Give the page ONE moment that is mind-blowing: something people would call a friend over to see, that only this subject could have, and that helps the visitor feel or understand [the thing] instead of decorating it. Put your whole effort into that single thing and make it as beautiful, smooth and convincing as you can; one thing done completely beats several done well. Put it where nobody can miss it: directly below the first screen, never behind other sections, and let its words fit that place. Everything the visitor can do and read today is still there; if your moment makes an existing part needless, say so in your report instead of removing it. The first screen still appears at once; the moment loads right after it.
>
> Look at the page first, think of several very different possibilities before you choose, and take the one you would remember a year later, not the easiest. Build it, look at it in motion, and keep going until it is really that good. The rest of the page keeps its look, content, facts, prices and functions; touch it only where the new moment needs it. Use no design skill and read none.
>
> Movement belongs to the subject and follows the scroll or the hand smoothly: never jerky or dizzying, and never several things moving at once. Things to operate answer beautifully. The type isn't dressed up as the theme (no stencil, handwriting or typewriter). Nothing is cut off or covered. [the user's taste, if the taste file says anything that fits this page]
>
> It runs smoothly (measure the frame times at 1440: `ONLY="[selector of your section]" node [this folder]/scripts/measure.mjs [page] [output folder]`), has an equally good version at 390, works with the keyboard, with reduced motion and without WebGL, and never slows down the opening of the page.
>
> Someone else is working on the rest of the page at the same time. So build a section of your own in files of your own, take colours, lettering and spacing from the page's variables, follow what the visitor has chosen on the page, and touch the existing files only where your section is hooked in. Let your moment grow out of what the first screen shows, without repeating it.

New scenes bring new faults, so the new section is hunted through (step 4) in its own copy as soon as it is finished. When that hunt and the one for the rest of the page are done, bringing the two together is one task of its own (in Mu: `join`), with this text:

> The page is in [folder of the page], a new section for it in [folder of the big moment]. Take the latest commit of each. Bring them together in the folder of the page and look at the joins: the same colours, lettering and spacing above, in and below the new section, no picture or fact told twice in a row, one part leading into the next, and the page still opens at once. Take out what the new section has made needless. Run `ONLY="[selector of the new section]" node [this folder]/scripts/hunt.mjs [page] [output folder]` once on the joined page, look at its pictures and at the sections right above and below the new one at 1440 and 390, and fix what joining has broken. Then commit.

Look at the joined page yourself when everything is done.

## 4. Fault hunt, by someone else again

A visitor soon finds what makers miss: a line drawn across a button, a picture cut off in just one combination of choices, an object attached to nothing. Makers tend to look at the page as it opens, and at shrunken overviews. So start fresh agents that designed nothing: with a big moment two, one for the rest of the page, which works in the builder's copy while the big moment is still being made, and one for that section, which works in the big moment's own copy as soon as the moment is finished; otherwise one. The rest may be split between two hunters (see Time). Each fixes only its own part and commits only its own files. Give them this text:

> [path] is [what it is]. Your part is [the section ... / everything except the section ... / the whole page]. [With two hunters: Someone else has the rest: change and commit only what belongs to your part, commit your files by path, and put faults you see in the other part in your report.] Hunt for faults. Use the page like a curious visitor: every control, every combination, the longest text, the extreme values, slow and fast scrolling, forwards and back, a resized window, at 1440 and 390 wide. Start `node [this folder]/scripts/hunt.mjs [path] [output folder]` in the background at once (`ONLY="[selector]"` before it for one section, `SKIP="[selector]"` for everything else) and look around yourself until it is done. Look at its pictures at full size, never as thumbnails; then look yourself where a script is blind: in the middle of movements, and at whether things make sense. Look for what is cut off, covered, crooked, cramped, unreadable, uneven beside its equals, jumping, floating, attached to nothing or lit from the wrong side. Give no opinions on taste. Write the whole list first, worst first, each fault with the steps to see it and a picture. Then fix them at their cause without changing the design, look again at each spot you touched and at its neighbours, and run the script once more with `AGAIN=1` before it: that repeats only the states that had faults, in seconds. Report what you fixed and what is left.

For the hunter of the big moment on a new page, add this sentence to the text, in brackets: "[In this copy only the first screen and the new section exist; the rest of the page is being made elsewhere and is missing on purpose, so missing sections and menu links that lead nowhere yet are not faults.]"

If it had to fix much, or something big, let one more fresh agent hunt; otherwise look at the fixed spots yourself. Tell the user what is left.

## 5. Check

Run `node <this folder>/scripts/check.mjs <page>` and look at the versions side by side. It finds script errors, outside requests, broken pictures, sideways scrolling and controls without a name. Fix faults only and leave the design alone. If the second pass broke something the first did well, bring that part back.

Then look over the page once more and correct only what really hurts: text you can't read, things that cover each other, cramped spacing. Never take away a drawing, a colour or a movement only because it is used a lot elsewhere. For drawings ask instead: does it show something of this subject, or could it stand on any website? After step 0, also hold the page against the layout note: is everything it promised there?

Tell the user what is finished, what is made up, and what could not be checked. Don't call it better than another version because an AI reviewer said so: in our tests such verdicts were close to guessing. Show both versions and let the user choose.
