// RANDR 1.6 — screen resources, outputs, crtcs and monitors.

import { RANDR } from 'rt:x11/server/protocol/randr.js'
import {
  crtc_gamma,
  crtc_gamma_size,
  crtc_info,
  get_crtc_transform,
  get_output_primary,
  get_output_property,
  get_panning,
  list_output_properties,
  monitors,
  output_info,
  provider_info,
  providers,
  query_output_property,
  query_version,
  screen_info,
  screen_resources,
  screen_size_range,
  set_crtc_gamma,
  set_screen_config,
  set_screen_size,
} from './randr-replies.js'
import { set_crtc_config, set_output_primary } from './randr-config.js'
export { notify_hotplug, notify_screen_change } from './randr-events.js'

export const extension = {
  name: 'RANDR',
  handle(ctx) {
    const r = ctx.req.r
    switch (ctx.req.data) {
      case RANDR.QueryVersion: return query_version(ctx, r)
      case RANDR.OldGetScreenInfo: return screen_info(ctx, r)
      case RANDR.SetScreenConfig: return set_screen_config(ctx, r)
      case RANDR.OldScreenChangeSelectInput: return select_input(ctx, r)
      case RANDR.SelectInput: return select_input(ctx, r)
      case RANDR.GetScreenInfo: return screen_info(ctx, r)
      case RANDR.GetScreenSizeRange: return screen_size_range(ctx)
      case RANDR.SetScreenSize: return set_screen_size(ctx, r)
      case RANDR.GetScreenResources: return screen_resources(ctx, r)
      case RANDR.GetOutputInfo: return output_info(ctx, r)
      case RANDR.ListOutputProperties: return list_output_properties(ctx, r)
      case RANDR.QueryOutputProperty: return query_output_property(ctx, r)
      case RANDR.ConfigureOutputProperty: return null
      case RANDR.ChangeOutputProperty: return null
      case RANDR.DeleteOutputProperty: return null
      case RANDR.GetOutputProperty: return get_output_property(ctx, r)
      case RANDR.GetCrtcInfo: return crtc_info(ctx, r)
      case RANDR.SetCrtcConfig: return set_crtc_config(ctx)
      case RANDR.GetCrtcGammaSize: return crtc_gamma_size(ctx, r)
      case RANDR.GetCrtcGamma: return crtc_gamma(ctx, r)
      case RANDR.SetCrtcGamma: return set_crtc_gamma(ctx, r)
      case RANDR.GetCrtcTransform: return get_crtc_transform(ctx, r)
      case RANDR.GetPanning: return get_panning(ctx, r)
      case RANDR.GetScreenResourcesCurrent: return screen_resources(ctx, r)
      case RANDR.SetOutputPrimary: return set_output_primary(ctx, r)
      case RANDR.GetOutputPrimary: return get_output_primary(ctx, r)
      case RANDR.GetProviders: return providers(ctx)
      case RANDR.GetProviderInfo: return provider_info(ctx, r)
      case RANDR.GetMonitors: return monitors(ctx, r)
      default: return ctx.bad()
    }
  },
}

const select_input = (ctx, r) => {
  const window = r.u32()
  const mask = r.u16()
  r.skip(2)
  ctx.state.randrSelections ??= new Map()
  ctx.state.randrSelections.set(ctx.client.id, { client: ctx.client.id, window, mask })
  ctx.state.randrSelection = { client: ctx.client.id, window, mask }
  return null
}
