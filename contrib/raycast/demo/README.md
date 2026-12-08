# Demo csx for Raycast screenshots

`csx` in this folder is a stand-in for csx. It prints made-up tabs, agents
and closed sessions, so screenshots of the extension show no real folders or
session titles. It answers only the calls that the extension makes. Focus
and open do nothing.

This folder is not part of the extension, so the Raycast Store does not get
it.

## Take screenshots

1. In `../csx-tabs`, run `npm run dev`.
2. In Raycast, open the settings of CSX Tabs. Set CSX Path to the full path
   of `csx` in this folder.
3. Open Search AI Sessions and Search Terminal Tabs, and capture each window
   with Raycast's window capture. Save the PNG files in `../csx-tabs/metadata/`.
4. Clear CSX Path when you are done.

The "last active" times are relative to the time when the extension runs csx.

## Test

In `../csx-tabs`, run `node --test ../demo/demo.test.ts`.
