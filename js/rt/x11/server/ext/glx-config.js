// glx-config — one table of visuals drives the legacy and 1.3 GLX replies.
// The reply headers carry counts, so every count here is derived from a list
// and a client reads exactly that many pairs past each config.

import {
  GLX_DRAWABLE_TYPE,
  GLX_RENDER_TYPE_BIT,
  GLX_FBCONFIG,
  GLX_SWAP_METHOD,
  GLX_TEXTURE_TARGET,
  GLX_VISUAL,
} from 'rt:x11/server/protocol/glx.js'
import { ROOT_VISUAL } from 'rt:x11/server/state.js'

const TRUE_COLOR = 4
const COLOR_BITS = 8
const DEPTH_BITS = 24
const STENCIL_BITS = 8
const BIND_TO_TEXTURE_TARGETS = GLX_TEXTURE_TARGET.Bit1D | GLX_TEXTURE_TARGET.Bit2D | GLX_TEXTURE_TARGET.BitRectangle
const DRAWABLE_TYPES = GLX_DRAWABLE_TYPE.Window | GLX_DRAWABLE_TYPE.Pixmap | GLX_DRAWABLE_TYPE.Pbuffer

const config = (visual, alpha) => ({
  visual,
  fbconfig: visual,
  alpha,
  buffer: COLOR_BITS * 3 + alpha,
})

export const visual_configs = () => [
  config(ROOT_VISUAL, 0),
  config(ROOT_VISUAL + 2, COLOR_BITS),
]

export const fbconfig_pairs = (screen, cfg) => [
  GLX_FBCONFIG.VisualID, cfg.visual,
  GLX_FBCONFIG.FBConfigID, cfg.fbconfig,
  GLX_FBCONFIG.XRenderable, 1,
  GLX_FBCONFIG.RenderType, GLX_RENDER_TYPE_BIT.RGBA,
  GLX_FBCONFIG.DrawableType, DRAWABLE_TYPES,
  GLX_FBCONFIG.XVisualType, GLX_VISUAL.TrueColor,
  GLX_FBCONFIG.ConfigCaveat, GLX_VISUAL.None,
  GLX_FBCONFIG.TransparentType, GLX_VISUAL.None,
  GLX_FBCONFIG.TransparentRedValue, GLX_FBCONFIG.DontCare,
  GLX_FBCONFIG.TransparentGreenValue, GLX_FBCONFIG.DontCare,
  GLX_FBCONFIG.TransparentBlueValue, GLX_FBCONFIG.DontCare,
  GLX_FBCONFIG.TransparentAlphaValue, GLX_FBCONFIG.DontCare,
  GLX_FBCONFIG.TransparentIndexValue, 0,
  GLX_FBCONFIG.RedSize, COLOR_BITS,
  GLX_FBCONFIG.GreenSize, COLOR_BITS,
  GLX_FBCONFIG.BlueSize, COLOR_BITS,
  GLX_FBCONFIG.AlphaSize, cfg.alpha,
  GLX_FBCONFIG.BufferSize, cfg.buffer,
  GLX_FBCONFIG.DepthSize, DEPTH_BITS,
  GLX_FBCONFIG.StencilSize, STENCIL_BITS,
  GLX_FBCONFIG.AccumRedSize, 0,
  GLX_FBCONFIG.AccumGreenSize, 0,
  GLX_FBCONFIG.AccumBlueSize, 0,
  GLX_FBCONFIG.AccumAlphaSize, 0,
  GLX_FBCONFIG.DoubleBuffer, 1,
  GLX_FBCONFIG.Stereo, 0,
  GLX_FBCONFIG.AuxBuffers, 0,
  GLX_FBCONFIG.Level, 0,
  GLX_FBCONFIG.SampleBuffers, 0,
  GLX_FBCONFIG.Samples, 0,
  GLX_FBCONFIG.SwapMethodOml, GLX_SWAP_METHOD.UndefinedOml,
  GLX_FBCONFIG.BindToTextureRgb, 1,
  GLX_FBCONFIG.BindToTextureRgba, 1,
  GLX_FBCONFIG.BindToMipmapTexture, 0,
  GLX_FBCONFIG.BindToTextureTargets, BIND_TO_TEXTURE_TARGETS,
  GLX_FBCONFIG.YInverted, GLX_FBCONFIG.DontCare,
  GLX_FBCONFIG.MaxPbufferWidth, screen.width,
  GLX_FBCONFIG.MaxPbufferHeight, screen.height,
  GLX_FBCONFIG.MaxPbufferPixels, screen.width * screen.height,
]

export const visual_pairs = () => [
  GLX_FBCONFIG.ConfigCaveat, GLX_VISUAL.None,
  GLX_FBCONFIG.TransparentType, GLX_VISUAL.None,
  GLX_FBCONFIG.TransparentRedValue, GLX_FBCONFIG.DontCare,
  GLX_FBCONFIG.TransparentGreenValue, GLX_FBCONFIG.DontCare,
  GLX_FBCONFIG.TransparentBlueValue, GLX_FBCONFIG.DontCare,
  GLX_FBCONFIG.TransparentAlphaValue, GLX_FBCONFIG.DontCare,
  GLX_FBCONFIG.TransparentIndexValue, 0,
  GLX_FBCONFIG.Samples, 0,
  GLX_FBCONFIG.SampleBuffers, 0,
  GLX_FBCONFIG.VisualSelectGroupSgix, 0,
]

export const visual_words = (cfg) => [
  cfg.visual, TRUE_COLOR, 1,
  COLOR_BITS, COLOR_BITS, COLOR_BITS, cfg.alpha,
  0, 0, 0, 0,
  1, 0,
  cfg.buffer,
  DEPTH_BITS,
  STENCIL_BITS,
  0, 0,
]
