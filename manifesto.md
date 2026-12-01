# The Cue manifesto

- **Be ready before everything is ready.** Open on demand and accept the first keystroke immediately. Results can arrive later. Exit when the palette closes.
- **One search, then narrow.** Put matches from every enabled provider in one ranked list. Use scope shortcuts when the user wants to look in just one place.
- **Make Enter predictable.** Highlight the first ranked match as results arrive. Once the user navigates to a row or activates it, keep that item selected while it still matches. Enter does the obvious thing; Ctrl+Enter shows alternatives; Escape backs out.
- **Borrow focus, then give it back.** Open on the keyboard-focused monitor. On dismissal, return focus where it came from. When the user chooses a destination, leave focus there.
- **Keep integrations separate.** Stile owns switching among open windows and workspaces, chromectl owns tabs, and Richclip owns clipboard history. A slow or missing provider must not make the others unusable.
- **Keep private data local and temporary.** Do not log or persist browser results or clipboard contents. Do not capture tab screenshots.
- **Keep Cue small.** Ship one native Rust binary. Prefer simple drawing and a small dependency set. No renderer for desktop effects, resident daemon or external plugin system in the first release.
