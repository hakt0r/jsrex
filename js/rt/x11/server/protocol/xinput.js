// XInputExtension: XI 1.x request set, XI2 minor opcodes and XI2 vocabularies.

export const XINPUT = Object.freeze({
  GetExtensionVersion: 1,
  ListInputDevices: 2,
  OpenDevice: 3,
  CloseDevice: 4,
  SetDeviceMode: 5,
  SelectExtensionEvent: 6,
  GetSelectedExtensionEvents: 7,
  ChangeDeviceDontPropagateList: 8,
  GetDeviceDontPropagateList: 9,
  GetDeviceMotionEvents: 10,
  ChangeKeyboardDevice: 11,
  ChangePointerDevice: 12,
  GrabDevice: 13,
  UngrabDevice: 14,
  GrabDeviceKey: 15,
  UngrabDeviceKey: 16,
  GrabDeviceButton: 17,
  UngrabDeviceButton: 18,
  AllowDeviceEvents: 19,
  GetDeviceFocus: 20,
  SetDeviceFocus: 21,
  GetFeedbackControl: 22,
  ChangeFeedbackControl: 23,
  GetDeviceKeyMapping: 24,
  ChangeDeviceKeyMapping: 25,
  GetDeviceModifierMapping: 26,
  SetDeviceModifierMapping: 27,
  GetDeviceButtonMapping: 28,
  SetDeviceButtonMapping: 29,
  QueryDeviceState: 30,
  SendExtensionEvent: 31,
  DeviceBell: 32,
  SetDeviceValuators: 33,
  GetDeviceControl: 34,
  ChangeDeviceControl: 35,
  ListDeviceProperties: 36,
  ChangeDeviceProperty: 37,
  DeleteDeviceProperty: 38,
  GetDeviceProperty: 39,
  XIQueryPointer: 40,
  XIWarpPointer: 41,
  XIChangeCursor: 42,
  XIChangeHierarchy: 43,
  XISetClientPointer: 44,
  XIGetClientPointer: 45,
  XISelectEvents: 46,
  XIQueryVersion: 47,
  XIQueryDevice: 48,
  XISetFocus: 49,
  XIGetFocus: 50,
  XIGrabDevice: 51,
  XIUngrabDevice: 52,
  XIAllowEvents: 53,
  XIPassiveGrabDevice: 54,
  XIPassiveUngrabDevice: 55,
  XIListProperties: 56,
  XIChangeProperty: 57,
  XIDeleteProperty: 58,
  XIGetProperty: 59,
  XIGetSelectedEvents: 60,
  XIBarrierReleasePointer: 61,
})

export const XINPUT_ERROR = Object.freeze({
  BadDevice: 0,
  BadEvent: 1,
  BadMode: 2,
  BadDeviceBusy: 3,
  BadClass: 4,
})

export const XINPUT_EVENT = Object.freeze({
  DeviceChanged: 1,
  KeyPress: 2,
  KeyRelease: 3,
  ButtonPress: 4,
  ButtonRelease: 5,
  Motion: 6,
  Enter: 7,
  Leave: 8,
  FocusIn: 9,
  FocusOut: 10,
  HierarchyChanged: 11,
  PropertyEvent: 12,
  RawKeyPress: 13,
  RawKeyRelease: 14,
  RawButtonPress: 15,
  RawButtonRelease: 16,
  RawMotion: 17,
  TouchBegin: 18,
  TouchUpdate: 19,
  TouchEnd: 20,
  TouchOwnership: 21,
  RawTouchBegin: 22,
  RawTouchUpdate: 23,
  RawTouchEnd: 24,
  BarrierHit: 25,
  BarrierLeave: 26,
  GesturePinchBegin: 27,
  GesturePinchUpdate: 28,
  GesturePinchEnd: 29,
  GestureSwipeBegin: 30,
  GestureSwipeUpdate: 31,
  GestureSwipeEnd: 32,
})

export const XI2_EVENT_MASK = Object.freeze({
  DeviceChanged: 1 << 1,
  KeyPress: 1 << 2,
  KeyRelease: 1 << 3,
  ButtonPress: 1 << 4,
  ButtonRelease: 1 << 5,
  Motion: 1 << 6,
  Enter: 1 << 7,
  Leave: 1 << 8,
  FocusIn: 1 << 9,
  FocusOut: 1 << 10,
  HierarchyChanged: 1 << 11,
  PropertyEvent: 1 << 12,
  RawKeyPress: 1 << 13,
  RawKeyRelease: 1 << 14,
  RawButtonPress: 1 << 15,
  RawButtonRelease: 1 << 16,
  RawMotion: 1 << 17,
  TouchBegin: 1 << 18,
  TouchUpdate: 1 << 19,
  TouchEnd: 1 << 20,
  TouchOwnership: 1 << 21,
  RawTouchBegin: 1 << 22,
  RawTouchUpdate: 1 << 23,
  RawTouchEnd: 1 << 24,
  BarrierHit: 1 << 25,
  BarrierLeave: 1 << 26,
})

export const XINPUT_DEVICE = Object.freeze({
  MasterPointer: 1,
  MasterKeyboard: 2,
  SlavePointer: 3,
  SlaveKeyboard: 4,
  FloatingSlave: 5,
})

export const XINPUT_DEVICE_ID = Object.freeze({
  AllDevices: 0,
  AllMasterDevices: 1,
})

export const XINPUT_CLASS = Object.freeze({
  Key: 0,
  Button: 1,
  Valuator: 2,
  Scroll: 3,
  Touch: 8,
  Gesture: 9,
})

export const XINPUT_MODE = Object.freeze({
  Relative: 0,
  Absolute: 1,
})

export const XINPUT_GRAB_MODE = Object.freeze({
  Sync: 0,
  Async: 1,
  Touch: 2,
})

export const XINPUT_GRAB_STATUS = Object.freeze({
  Success: 0,
  AlreadyGrabbed: 1,
  InvalidTime: 2,
  NotViewable: 3,
  Frozen: 4,
})

export const XINPUT_ALLOW = Object.freeze({
  AsyncDevice: 0,
  SyncDevice: 1,
  ReplayDevice: 2,
  AsyncPairedDevice: 3,
  AsyncPair: 4,
  SyncPair: 5,
  AcceptTouch: 6,
  RejectTouch: 7,
})

export const XINPUT_PROPERTY_MODE = Object.freeze({
  Replace: 0,
  Prepend: 1,
  Append: 2,
})

export const XINPUT_PROPERTY_FLAG = Object.freeze({
  Deleted: 0,
  Created: 1,
  Modified: 2,
})

export const XINPUT_SCROLL_TYPE = Object.freeze({
  Vertical: 1,
  Horizontal: 2,
})

export const XINPUT_SCROLL_FLAG = Object.freeze({
  NoEmulation: 1 << 0,
  Preferred: 1 << 1,
})

export const XINPUT_TOUCH_MODE = Object.freeze({
  DirectTouch: 1,
  DependentTouch: 2,
})

export const XINPUT_HIERARCHY = Object.freeze({
  AddMaster: 1,
  RemoveMaster: 2,
  AttachSlave: 3,
  DetachSlave: 4,
  AttachToMaster: 1,
  Floating: 2,
})

export const XINPUT_HIERARCHY_FLAG = Object.freeze({
  MasterAdded: 1 << 0,
  MasterRemoved: 1 << 1,
  SlaveAdded: 1 << 2,
  SlaveRemoved: 1 << 3,
  SlaveAttached: 1 << 4,
  SlaveDetached: 1 << 5,
  DeviceEnabled: 1 << 6,
  DeviceDisabled: 1 << 7,
})

export const XINPUT_DEVICE_CHANGE = Object.freeze({
  SlaveSwitch: 1,
  DeviceChange: 2,
})

export const XINPUT_ANY_MODIFIER = 0x80000000
