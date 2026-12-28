// XFIXES 6.0 minor opcodes, events, errors and selection masks.

export const XFIXES = Object.freeze({
  QueryVersion: 0,
  ChangeSaveSet: 1,
  SelectSelectionInput: 2,
  SelectCursorInput: 3,
  GetCursorImage: 4,
  CreateRegion: 5,
  CreateRegionFromBitmap: 6,
  CreateRegionFromWindow: 7,
  CreateRegionFromGC: 8,
  CreateRegionFromPicture: 9,
  DestroyRegion: 10,
  SetRegion: 11,
  CopyRegion: 12,
  UnionRegion: 13,
  IntersectRegion: 14,
  SubtractRegion: 15,
  InvertRegion: 16,
  TranslateRegion: 17,
  RegionExtents: 18,
  FetchRegion: 19,
  SetGCClipRegion: 20,
  SetWindowShapeRegion: 21,
  SetPictureClipRegion: 22,
  SetCursorName: 23,
  GetCursorName: 24,
  GetCursorImageAndName: 25,
  ChangeCursor: 26,
  ChangeCursorByName: 27,
  ExpandRegion: 28,
  HideCursor: 29,
  ShowCursor: 30,
  CreatePointerBarrier: 31,
  DestroyPointerBarrier: 32,
  SetClientDisconnectMode: 33,
  GetClientDisconnectMode: 34,
})

export const XFIXES_ERROR = Object.freeze({
  BadRegion: 0,
  BadBarrier: 1,
})

export const XFIXES_EVENT = Object.freeze({
  SelectionNotify: 0,
  CursorNotify: 1,
})

export const XFIXES_SAVE_SET = Object.freeze({
  Insert: 0,
  Delete: 1,
})

export const XFIXES_SELECTION = Object.freeze({
  SetSelectionOwner: 0,
  SelectionWindowDestroy: 1,
  SelectionClientClose: 2,
})

export const XFIXES_SELECTION_MASK = Object.freeze({
  SetSelectionOwner: 1 << 0,
  SelectionWindowDestroy: 1 << 1,
  SelectionClientClose: 1 << 2,
})

export const XFIXES_CURSOR_NOTIFY = Object.freeze({
  DisplayCursor: 0,
})

export const XFIXES_CURSOR_NOTIFY_MASK = Object.freeze({
  DisplayCursor: 1 << 0,
})

export const XFIXES_BARRIER_DIRECTION = Object.freeze({
  PositiveX: 1 << 0,
  PositiveY: 1 << 1,
  NegativeX: 1 << 2,
  NegativeY: 1 << 3,
})
