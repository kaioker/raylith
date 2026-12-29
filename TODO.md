# To do

Work put off for later, roughly in order. When something here is done, the same commit takes it off the list and updates the [README](README.md).

## Next

- [ ] **A proper diff behind "diff".** The *diff* link on one of Claude's edits just opens the file. It should show the file before and after that edit, as a diff.

## Tabs side by side

Today there's one tab bar with one tab in front. Each side gets its own. Each step can ship by itself:

- [ ] **Tab groups in the code**, with nothing to see yet. The riskiest step: it touches opening, closing, dragging and moving tabs between windows.
- [ ] **Splitting:** *Split Right* on a tab's right-click menu, and `Cmd+\` / `Ctrl+\` outside the terminal. Files and reviews open on the side Claude isn't on. Shortcuts, Save and the status bar act on the side clicked last.
- [ ] **Dragging:** a tab dropped on the left or right edge splits; dropped on the other side, it moves there. A highlight shows where it will land. (Dropping a tab over the editor opens a new window today; that would then take a drop outside Raylith, or *Move to New Window*.)
- [ ] **Restoring** the split, its widths and each side's tabs on reconnecting.
- [ ] Maybe later: the same file or conversation on both sides, and stacking top and bottom.

## Further out

- [ ] Search across files
- [ ] Language servers
- [ ] Windows hosts
- [ ] Linux and Windows installers
- [ ] Signed, notarized releases
