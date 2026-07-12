// Component classes are now pure style-free marker classes, not Tailwind v4
// `@utility` names — the `@utility` component layer was removed from
// tailwind.css and its styling now lives in `shared/ui` components + inline
// utilities on the elements themselves, so match these markers as plain
// class selectors. A few elements have no stable class of their own (feed
// markers, connection pill, tab strips, the keybar's keys/knob) — those
// carry a small additive marker class kept alongside their inline utility
// soup purely for this registry. xterm DOM, `#app`, text, and aria-label
// selectors target external/global/semantic hooks and stay literal.
export const selectors = {
  sessionButton: 'button.sess-row',
  appbar: '.shell-bar',
  appbarNav: '.shell-bar .shell-nav',
  appTitle: '.shell-bar .shell-title',
  openTerminalButton: '.shell-bar button:has-text("Terminal")',
  tabbar: '.tabbar',
  terminalSettingsRow: '.settings-tgroup button.settings-trow:has-text("Terminal")',
  connectionPill: '.conn',
  promptMarker: '.feed-line .prm',
  feedLine: '.feed-line',
  step: '.feed-line .step',
  deletedHunkLine: '.hl-del',
  addedHunkLine: '.hl-add',
  caret: '.caret',
  terminalTabButton: '.tabbar button:has-text("Terminal")',
  summaryTabButton: '.tabbar button:has-text("Summary")',
  filesTabButton: '.tabbar button:has-text("Files")',
  filesRow: 'button.fsrow',
  filesCrumb: 'button.fscrumb',
  filesPre: 'pre.fspre',
  terminalPickerEyebrow: '.eyebrow',
  keybarKey: 'nav.keybar .key',
  termHost: '.termhost',
  terminalScreen: '.xterm-screen',
  terminalTabs: '.termtabs',
  terminalTabItem: '[data-terminal-tab]',
  keybar: 'nav.keybar',
  xtermHelperTextarea: '.xterm-helper-textarea',
  xtermRows: '.xterm-rows',
  appRoot: '#app',
  manifestLink: 'link[rel="manifest"]',
  scrollRollerKnob: '.knob',
};
