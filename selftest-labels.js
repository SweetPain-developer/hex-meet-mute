/* Label-interpretation check for the Meet microphone button (no DOM needed). */
const cases = [
  ["Desactivar micrófono", null, false],
  ["Activar micrófono", null, true],
  ["Turn off microphone", null, false],
  ["Turn on microphone", null, true],
  ["Unmute microphone", null, true],
  ["Mute microphone", null, false],
  ["Micrófono", "true", true],
  ["Micrófono", "false", false],
];
let bad = 0;
for (const [label, attr, want] of cases) {
  let muted = null;
  if (attr === "true") muted = true;
  else if (attr === "false") muted = false;
  if (muted === null) {
    const l = label.toLowerCase();
    if (/(^|\W)(activar|turn on|unmute)\b/.test(l)) muted = true;
    else if (/(^|\W)(desactivar|turn off|mute)\b/.test(l)) muted = false;
  }
  const ok = muted === want;
  if (!ok) bad++;
  console.log(`${ok ? "ok  " : "FAIL"} label=${label} attr=${attr} -> ${muted}`);
}
process.exit(bad ? 1 : 0);
