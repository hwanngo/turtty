import type { ReactNode } from "react";
import type { Role } from "../protocol";

const s = (count: number) => (count === 1 ? "" : "s");

export const en = {
  // Shared
  cancel: "Cancel",
  close: "Close",
  back: "Back",
  save: "Save",
  remove: "Remove",
  name: "Name",
  copied: "Copied",
  copyLink: "Copy link",
  copyCommand: "Copy command",
  tryAgain: "Try again",
  online: "Online",
  offline: "Offline",
  justNow: "just now",
  settings: "Settings",
  roles: { owner: "Owner", operator: "Operator", viewer: "Viewer" } as Record<Role | "owner", string>,
  roleDetails: { operator: "Types, creates and ends sessions", viewer: "Watches sessions" } as Record<Role, string>,

  // Navigation
  machines: "Machines",
  goTo: "Go to…",
  addMachine: "Add a machine",
  newSession: "New session",
  newSessionOn: (machine: string) => `New session on ${machine}`,
  endSession: (session: string) => `End ${session}`,
  noSessions: "No sessions",
  allSessions: "All sessions",
  hideSidebar: "Hide the sidebar",
  showSidebar: "Show the sidebar",
  closeTab: (name: string) => `Close tab ${name}`,
  sessionOn: (session: string, machine: string) => `${session} on ${machine}`,
  session: "Session",
  bell: "Bell",
  machineMissing: "Machine not found",
  machineMissingDetail: "It was removed, or is no longer shared with you.",
  searchPlaceholder: "Session, machine or action",
  results: "Results",
  machine: "Machine",
  nothingMatches: (query: string) => `Nothing matches “${query}”.`,

  // Start page
  sessions: "Sessions",
  running: (count: number) => (count === 0 ? "Nothing is running." : `${count} running`),
  sharedBy: (owner: string) => `shared by ${owner}`,
  offlineDetail: (seen: ReactNode) => (
    <>Offline{seen && <>, last seen {seen}</>}. Its sessions keep running and return when it reconnects.</>
  ),
  loadingSessions: "Loading sessions",
  started: (when: ReactNode) => <>Started {when}</>,
  runningNow: "Running",
  active: (when: ReactNode) => <>Active {when}</>,
  attached: (count: number) => `${count} attached`,
  firstMachine: "Connect your first machine",
  firstMachineDetail:
    "Run a small service on a Linux or macOS machine, and its tmux sessions appear here. It only connects out, so there is no port to open.",
  addFirstMachine: "Add your first machine",

  // Dialogs
  startWith: "Start with",
  create: "Create",
  endTitle: (session: string) => `End ${session}?`,
  endAction: "End session",
  endDetail: (machine: string) => `This stops every program running in it on ${machine}, for everyone.`,
  installDetail: (command: ReactNode) => (
    <>
      Install {command} on a Linux or macOS machine. It connects out to this hub, so the machine needs no public
      address or open port.
    </>
  ),
  runWithin: "Then run this there within 10 minutes:",
  startService: "Finally, start the service. The machine then appears in the list by itself.",
  pairWarning:
    "Whoever runs the pairing command first connects their machine to your account, so keep it to yourself.",
  createPairCode: "Create a pairing code",
  isConnected: (machine: string) => `${machine} is connected.`,
  operatorWarning: (user: ReactNode, host: string) => (
    <>
      Operators can run any command as {user} on {host}. Programs they start can keep running after you remove them.
    </>
  ),
  viewerWarning: "Viewers see everything shown in every session, including secrets.",
  shareTitle: (machine: string) => `Share ${machine}`,
  shareLinkDetail:
    "Send this link to one person. It works once, for 3 days, and lets them create an account if they have none.",
  theyBecome: "They become",
  createInvite: "Create an invitation link",
  pendingInvite: "Invitation link, not used yet",
  expires: (when: ReactNode) => <>Expires {when}</>,
  cancelInvite: "Cancel invitation",

  // Machine page
  runsAs: "Runs as",
  userOnHost: (user: string, host: string) => `${user} on ${host}`,
  owner: "Owner",
  you: "You",
  yourRole: "Your role",
  lastConnected: "Last connected",
  never: "Never",
  key: "Key",
  access: "Access",
  machineAlerts: "When a session here rings the bell",
  machineAlertsDetail: "On every device where you turned notifications on in the settings.",
  on: "On",
  off: "Off",
  sharedWithYou: (owner: string) => `${owner} shared this machine with you.`,
  leaveMachine: "Leave this machine",
  leaveTitle: (machine: string) => `Leave ${machine}?`,
  leave: "Leave",
  leaveDetail: "You need a new invitation to come back.",
  sharedWith: "Shared with",
  share: "Share",
  onlyYou: "Only you can reach this machine.",
  changeRoleOf: (name: string) => `Change role of ${name}`,
  removeOne: (name: string) => `Remove ${name}`,
  removeTitle: (name: string) => `Remove ${name}?`,
  removeMemberDetail:
    "They are disconnected at once. Programs they started keep running, so check the sessions if you no longer trust them.",
  rename: "Rename",
  renameMachine: "Rename machine",
  removeMachine: "Remove machine",
  removeMachineDetail: "Everyone is disconnected. Sessions on the machine keep running.",
  removeMachineKey: (command: ReactNode) => <>Run {command} there to delete its key too.</>,
  roleOf: (name: string) => `Role of ${name}`,
  role: "Role",

  // Settings
  hubOwner: "Owner of this hub",
  member: "Member",
  signOut: "Sign out",
  signOutEverywhere: "Sign out everywhere",
  appearance: "Appearance",
  appearanceDetail: "Kept in this browser.",
  theme: "Theme",
  themes: { system: "System", light: "Light", dark: "Dark" },
  languageLabel: "Language",
  terminalTheme: "Terminal theme",
  sameAsApp: "Same as the app",
  textSize: "Terminal text size",
  notifications: "Notifications",
  pushDetail: "Tell this device when a session rings the bell and you are not looking at it.",
  pushOn: (command: ReactNode) => (
    <>On for this device. Many programs ring when they need you. For any other, add {command} after your command.</>
  ),
  pushInstall:
    "iPhone and iPad allow this only for apps on the home screen. In Safari, tap Share, then Add to Home Screen, and open turtty from there.",
  pushBlocked: "This browser blocks notifications from turtty. Allow them in its settings for this site.",
  pushUnsupported: "This browser does not support notifications.",
  turnOn: "Turn on",
  turnOff: "Turn off",
  passkeys: "Passkeys",
  secondDevice: "Add a second device so that losing this one does not lock you out.",
  addDevice: "Add a device",
  thisSignIn: "(this sign-in)",
  lastUsed: (when: ReactNode) => <>Last used {when}</>,
  added: (when: ReactNode) => <>Added {when}</>,
  deviceLinkDetail:
    "Open this link on your other device within 10 minutes. It gives full access to your account, so do not share it.",
  removePasskeyDetail: "Browsers signed in with this passkey are signed out.",
  people: "People",
  invite: "Invite someone",
  machineCount: (count: number) => `${count} machine${s(count)}`,
  inviteDetail:
    "This link creates one account on your hub. It works once, for 3 days. They cannot see your machines unless you share one.",
  removeUserDetail: "Their account and their machines are removed from this hub.",
  activity: "Activity",
  activityDetail: "The last 90 days.",
  showAll: "Show all",
  licenses: "Licenses",
  actions: {
    add_passkey: "Added a passkey",
    cancel_invite: "Cancelled an invitation",
    change_role: "Changed a role",
    connect: "Machine connected",
    create_code: "Created a link",
    enable_push: "Turned on notifications on a device",
    join: "Joined a machine",
    leave: "Lost access to a machine",
    open: "Opened a machine",
    pair: "Added a machine",
    recover: "Restored the owner account",
    remove_machine: "Removed a machine",
    remove_passkey: "Removed a passkey",
    remove_user: "Removed a person",
    sign_in: "Signed in",
    sign_out: "Signed out",
  } as Record<string, string>,

  // Signing in
  tagline: ["Your tmux sessions,", "from any browser"] as [string, string],
  noOwner: "This hub has no owner yet",
  noOwnerDetail:
    "Open the setup link printed when the hub started. To get a new one, run this on the hub's machine:",
  noOwnerCloudflare: "On Cloudflare, use the setup code you chose when deploying.",
  signInTitle: "Sign in to reach your terminals",
  signIn: "Sign in with a passkey",
  newHere: "New here, or on a new device?",
  newHereDetail:
    "Open the invitation you were sent. For a new device, choose “Add a device” in the settings of a browser that is already signed in.",
  linkOrCode: "Link or code",
  continue: "Continue",
  badLink: "This link does not work",
  badLinkDetail: "Links work once and expire, so ask for a new one.",
  toStart: "Go to the start page",
  checkingLink: "Checking the link…",
  pairTitle: "This code connects a machine",
  pairDetail: "Run this on the machine you want to add:",
  invites: (inviter: string, role: Role, machine: string) =>
    `${inviter} invites you to ${role === "operator" ? "control" : "watch"} ${machine}`,
  invitesHub: (inviter: string) => `${inviter} invites you to this hub`,
  signedInAs: (name: string) => `You are signed in as ${name}.`,
  accept: "Accept",
  notNow: "Not now",
  addThisDevice: "Add this device to your account",
  createOwner: "Create the owner account",
  restoreOwner: "Restore the owner account",
  yourName: "Your name",
  yourNameHint: "People you share machines with see this name.",
  createPasskey: "Create a passkey",
  passkeyDetail: "A passkey replaces a password. Your device keeps it and asks for your fingerprint, face or PIN.",
  restoreWarning: "This signs the owner out of every other browser.",
  haveAccount: "I already have an account",

  // Terminal
  watching: "You are watching. Only operators can type.",
  connecting: "Connecting… Typing is paused.",
  machineOffline: "This machine is offline. The session continues here when it is back.",
  sessionEnded: "This session has ended.",
  closeThisTab: "Close tab",
  reconnect: "Reconnect",
  detached: "Detached. The session is still running.",
  dismiss: "Dismiss",
  copy: "Copy",
  ignore: "Ignore",
  wantsToCopy: (count: string) => `The session wants to copy ${count} characters to your clipboard.`,
  noCopying: "The browser did not allow copying.",
  noPasting: "The browser did not allow reading the clipboard.",
  terminalKeys: "Terminal keys",
  arrows: { up: "Up", down: "Down", left: "Left", right: "Right" },
  paste: "Paste",
  selectText: "Select text",
  selectTextDetail: "Everything on the screen, as plain text.",
  touchScrollHint: "To scroll by touch, turn on the mouse in tmux: set -g mouse on",

  /** Messages from the hub and the machines, by their English text. Empty here, full in every translation. */
  errors: {} as Record<string, string>,
};

export type Dictionary = typeof en;
