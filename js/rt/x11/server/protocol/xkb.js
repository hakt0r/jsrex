// XKEYBOARD 1.0 minor opcodes, event subcodes and server-state field masks.

export const XKB = Object.freeze({
  UseExtension: 0,
  SelectEvents: 1,
  Bell: 3,
  GetState: 4,
  LatchLockState: 5,
  GetControls: 6,
  SetControls: 7,
  GetMap: 8,
  SetMap: 9,
  GetCompatMap: 10,
  SetCompatMap: 11,
  GetIndicatorState: 12,
  GetIndicatorMap: 13,
  SetIndicatorMap: 14,
  GetNamedIndicator: 15,
  SetNamedIndicator: 16,
  GetNames: 17,
  SetNames: 18,
  GetGeometry: 19,
  SetGeometry: 20,
  PerClientFlags: 21,
  ListComponents: 22,
  GetKbdByName: 23,
  GetDeviceInfo: 24,
  SetDeviceInfo: 25,
  SetDebuggingFlags: 101,
})

export const XKB_ERROR = Object.freeze({
  BadKeyboard: 0,
})

export const XKB_EVENT = Object.freeze({
  NewKeyboardNotify: 0,
  MapNotify: 1,
  StateNotify: 2,
  ControlsNotify: 3,
  IndicatorStateNotify: 4,
  IndicatorMapNotify: 5,
  NamesNotify: 6,
  CompatMapNotify: 7,
  BellNotify: 8,
  ActionMessage: 9,
  AccessXNotify: 10,
  ExtensionDeviceNotify: 11,
})

export const XKB_EVENT_MASK = Object.freeze({
  NewKeyboardNotify: 1 << 0,
  MapNotify: 1 << 1,
  StateNotify: 1 << 2,
  ControlsNotify: 1 << 3,
  IndicatorStateNotify: 1 << 4,
  IndicatorMapNotify: 1 << 5,
  NamesNotify: 1 << 6,
  CompatMapNotify: 1 << 7,
  BellNotify: 1 << 8,
  ActionMessage: 1 << 9,
  AccessXNotify: 1 << 10,
  ExtensionDeviceNotify: 1 << 11,
})

export const XKB_STATE = Object.freeze({
  ModifierState: 1 << 0,
  ModifierBase: 1 << 1,
  ModifierLatch: 1 << 2,
  ModifierLock: 1 << 3,
  GroupState: 1 << 4,
  GroupBase: 1 << 5,
  GroupLatch: 1 << 6,
  GroupLock: 1 << 7,
  CompatState: 1 << 8,
  GrabMods: 1 << 9,
  CompatGrabMods: 1 << 10,
  LookupMods: 1 << 11,
  CompatLookupMods: 1 << 12,
  PointerButton: 1 << 13,
})

export const XKB_MAP_COMPONENT = Object.freeze({
  KeyTypes: 1 << 0,
  KeySyms: 1 << 1,
  ModifierMap: 1 << 2,
  ExplicitComponents: 1 << 3,
  KeyActions: 1 << 4,
  KeyBehaviors: 1 << 5,
  VirtualMods: 1 << 6,
  VirtualModMap: 1 << 7,
})

export const XKB_COMPONENT = Object.freeze({
  ClientMap: 1 << 0,
  ServerMap: 1 << 1,
  CompatMap: 1 << 2,
  IndicatorMap: 1 << 3,
  Names: 1 << 4,
  Geometry: 1 << 5,
  Controls: 1 << 6,
})

export const XKB_USE_CORE_KBD = 0x0100
export const XKB_USE_CORE_PTR = 0x0200
export const XKB_ALL_COMPONENTS = 0x7f
export const XKB_ALL_STATE_COMPONENTS = 0x3fff
