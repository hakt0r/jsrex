// GLX 1.4 request opcodes, drawable kinds, render types and FBConfig attributes.

export const GLX = Object.freeze({
  Render: 1,
  RenderLarge: 2,
  CreateContext: 3,
  DestroyContext: 4,
  MakeCurrent: 5,
  IsDirect: 6,
  QueryVersion: 7,
  WaitGL: 8,
  WaitX: 9,
  CopyContext: 10,
  SwapBuffers: 11,
  UseXFont: 12,
  CreateGLXPixmap: 13,
  GetVisualConfigs: 14,
  DestroyGLXPixmap: 15,
  VendorPrivate: 16,
  VendorPrivateWithReply: 17,
  QueryExtensionsString: 18,
  QueryServerString: 19,
  ClientInfo: 20,
  GetFBConfigs: 21,
  CreatePixmap: 22,
  DestroyPixmap: 23,
  CreateNewContext: 24,
  QueryContext: 25,
  MakeContextCurrent: 26,
  CreatePbuffer: 27,
  DestroyPbuffer: 28,
  GetDrawableAttributes: 29,
  ChangeDrawableAttributes: 30,
  CreateWindow: 31,
  DestroyWindow: 32,
  SetClientInfoARB: 33,
  CreateContextAttribsARB: 34,
  SetClientInfo2ARB: 35,
  SwapInterval: 40,
  SwapIntervalSGI: 65536,
})

export const GLX_ERROR = Object.freeze({
  BadContext: 0,
  BadContextState: 1,
  BadDrawable: 2,
  BadPixmap: 3,
  BadContextTag: 4,
  BadCurrentWindow: 5,
  BadRenderRequest: 6,
  BadLargeRequest: 7,
  UnsupportedPrivateRequest: 8,
  BadFBConfig: 9,
  BadPbuffer: 10,
  BadCurrentDrawable: 11,
  BadWindow: 12,
  BadProfileARB: 13,
})

export const GLX_EVENT = Object.freeze({
  PbufferClobber: 0,
  BufferSwapComplete: 1,
})

export const GLX_DRAWABLE = Object.freeze({
  Pixmap: 0x8021,
  Window: 0x8022,
  Pbuffer: 0x8023,
})

export const GLX_DRAWABLE_TYPE = Object.freeze({
  Window: 1 << 0,
  Pixmap: 1 << 1,
  Pbuffer: 1 << 2,
})

export const GLX_RENDER_TYPE_BIT = Object.freeze({
  RGBA: 1 << 0,
  ColorIndex: 1 << 1,
})

export const GLX_FBCONFIG = Object.freeze({
  DontCare: 0xffffffff,
  BufferSize: 0x2,
  Level: 0x3,
  Rgba: 0x4,
  DoubleBuffer: 0x5,
  Stereo: 0x6,
  AuxBuffers: 0x7,
  RedSize: 0x8,
  GreenSize: 0x9,
  BlueSize: 0xa,
  AlphaSize: 0xb,
  DepthSize: 0xc,
  StencilSize: 0xd,
  AccumRedSize: 0xe,
  AccumGreenSize: 0xf,
  AccumBlueSize: 0x10,
  AccumAlphaSize: 0x11,
  ConfigCaveat: 0x20,
  XVisualType: 0x22,
  TransparentType: 0x23,
  TransparentIndexValue: 0x24,
  TransparentRedValue: 0x25,
  TransparentGreenValue: 0x26,
  TransparentBlueValue: 0x27,
  TransparentAlphaValue: 0x28,
  VisualID: 0x800b,
  Screen: 0x800c,
  NonConformantConfig: 0x800d,
  DrawableType: 0x8010,
  RenderType: 0x8011,
  XRenderable: 0x8012,
  FBConfigID: 0x8013,
  RGBA: 0x8014,
  ColorIndexType: 0x8015,
  MaxPbufferWidth: 0x8016,
  MaxPbufferHeight: 0x8017,
  MaxPbufferPixels: 0x8018,
  OptimalPbufferWidthSgix: 0x8019,
  OptimalPbufferHeightSgix: 0x801a,
  PreservedContents: 0x801b,
  LargestPbuffer: 0x801c,
  Width: 0x801d,
  Height: 0x801e,
  EventMask: 0x801f,
  Damaged: 0x8020,
  Saved: 0x8021,
  VisualSelectGroupSgix: 0x8028,
  SwapMethodOml: 0x8060,
  SampleBuffers: 0x186a0,
  Samples: 0x186a1,
  BindToTextureRgb: 0x20d0,
  BindToTextureRgba: 0x20d1,
  BindToMipmapTexture: 0x20d2,
  BindToTextureTargets: 0x20d3,
  YInverted: 0x20d4,
})

export const GLX_VISUAL = Object.freeze({
  None: 0x8000,
  SlowConfig: 0x8001,
  TrueColor: 0x8002,
  DirectColor: 0x8003,
  PseudoColor: 0x8004,
  StaticColor: 0x8005,
  GrayScale: 0x8006,
  StaticGray: 0x8007,
})

export const GLX_STRING = Object.freeze({
  Vendor: 0x1,
  Version: 0x2,
  Extensions: 0x3,
})

export const GLX_SWAP_METHOD = Object.freeze({
  UndefinedOml: 0x8063,
})

export const GLX_TEXTURE_TARGET = Object.freeze({
  Bit1D: 0x1,
  Bit2D: 0x2,
  BitRectangle: 0x4,
})
