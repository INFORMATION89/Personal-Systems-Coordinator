# Writing rules

Every agent and person writing prose in an INFORMATION89 repository follows these rules. Prose means READMEs, docs, code comments, commit messages, PR descriptions, release notes and text the app shows. Code, commands, file names, quotes and numbers stay exactly as they are.

## Before you write

Decide who reads it and what they need to do next. Put that first. A README opens with what the project is. A PR description opens with what changed. A reply opens with the answer.

## Rules

1. **Say it plainly.** Use the word a person would use out loud. "Use", not "leverage". "Fast" only with a number next to it.
2. **State things, don't stage them.** No "It's not X, it's Y". No "Here's the thing:" or "The truth is". No rhetorical questions answered in the next sentence. No punchy one-line closer at the end of a paragraph.
3. **Give the fact instead of the adjective.** "Syncs a 2 GB folder in 40 seconds", not "blazing-fast, powerful sync". If you can't measure it, describe what it does.
4. **Be honest about status.** Say what works, what doesn't, and what is experimental. Don't call something done, stable or tested unless it is.
5. **Write about the subject, not the document.** Cut "This README will walk you through" and "The table below shows". Show the table.
6. **Don't repeat the heading.** Under "## Sync", skip "Sync is important." Start with how sync works.
7. **Vary the rhythm.** Don't group everything in threes. Mix short and long sentences. Don't start three sentences in a row the same way.
8. **No em dashes.** Use a period, a comma, a colon or parentheses.
9. **Active voice.** A person, the app or the command does the thing. "PSC keeps both versions", not "Both versions are kept".
10. **Things don't want, try, help or guide.** Say what a person can do or what the code does. Write "database structure", not "the database's structure". If someone causes it, say so: "Tap ✕ to close the sheet."
11. **Format only when it helps.** Lists for parallel items, tables for comparisons, headings when there are real sections. Bold only for a term the reader must find. No emoji in headings.
12. **No chatbot leftovers.** No "Great question", "I hope this helps", "Feel free to", "Happy coding!" or "Let's dive in".
13. **Read it aloud.** If it sounds like a report generated from data, rewrite it.

## Words to avoid

One of these alone proves nothing. Three in a paragraph means rewrite it.

| Avoid | Write instead |
|---|---|
| delve, dive into | look at, explain |
| leverage, utilize | use |
| seamless, effortless | say what the user does |
| robust, powerful, cutting-edge | say what it handles |
| crucial, pivotal, vital | important, or nothing |
| landscape, ecosystem, realm | the actual field or tool |
| showcase, underscore, highlight (as verbs) | show |
| additionally, furthermore, moreover | also, or start a new sentence |
| comprehensive | complete, or list what it covers |
| testament to, tapestry, journey | cut it |
| streamline, empower, unlock | say what got easier |

## Text in the app

- Read the code first, so the words match what the button or dialog really does. If you can't confirm something, say so in your report instead of guessing.
- Name a button with its verb and its target: "Delete 3 notes", not "OK".
- Keep what someone needs to decide: what's affected, how many, whether it can be undone and, after an error, what was saved. Cut the rest.

## Commits and pull requests

- Commit subject: what changed, in the imperative, under 72 characters ("Add conflict view to the Android app").
- PR description: what a reader sees before and after, then why, then how if it isn't obvious. Follow the repository's PR template when there is one.

## Final check

Before you finish, search the text for `—`, the words above, "not just", "here's" and "!". Fix what you find. Then compare with the original: names, numbers, commands and links must be unchanged.

## Sources

Written in our own words from these projects:

- [blader/humanizer](https://github.com/blader/humanizer) (MIT)
- [hardikpandya/stop-slop](https://github.com/hardikpandya/stop-slop) (MIT)
- [yzhao062/agent-style](https://github.com/yzhao062/agent-style) (rules under CC BY 4.0)
- [rileycx/better-microcopy](https://github.com/rileycx/better-microcopy) (0BSD)
- Rule 13 comes from the Solstice writing rules (`docs/WRITING.md`, added 2026-11-21).
