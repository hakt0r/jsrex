// XTEST 2.2 request opcodes and FakeInput event types.

export const XTEST = Object.freeze({
  GetVersion: 0,
  CompareCursor: 1,
  FakeInput: 2,
  GrabControl: 3,
})

export const XTEST_FAKE_INPUT = Object.freeze({
  KeyPress: 2,
  KeyRelease: 3,
  ButtonPress: 4,
  ButtonRelease: 5,
  MotionNotify: 6,
})

export const XTEST_CURRENT_CURSOR = 1
export const XTEST_NAME = 'XTEST'
export const XTEST_VERSION = Object.freeze({ major: 2, minor: 2 })
