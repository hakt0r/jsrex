export const SET_MAP_FIELDS = [
  ['device', 'u16'], ['present', 'u16'], ['flags', 'u16'],
  ['min', 'u8'], ['max', 'u8'], ['firstType', 'u8'], ['nTypes', 'u8'],
  ['firstKeySym', 'u8'], ['nKeySyms', 'u8'], ['totalSyms', 'u16'],
  ['firstKeyAct', 'u8'], ['nKeyActs', 'u8'], ['totalActs', 'u16'],
  ['firstKeyBehavior', 'u8'], ['nKeyBehaviors', 'u8'], ['totalKeyBehaviors', 'u8'],
  ['firstKeyExplicit', 'u8'], ['nKeyExplicit', 'u8'], ['totalKeyExplicit', 'u8'],
  ['firstModMapKey', 'u8'], ['nModMapKeys', 'u8'], ['totalModMapKeys', 'u8'],
  ['firstVModMapKey', 'u8'], ['nVModMapKeys', 'u8'], ['totalVModMapKeys', 'u8'],
  ['virtualMods', 'u16'],
]
export const GET_COMPAT_FIELDS = [
  ['device', 'u16'], ['groups', 'u8'], ['getAllSI', 'u8'], ['firstSI', 'u16'], ['nSI', 'u16'],
]
export const SET_COMPAT_FIELDS = [
  ['device', 'u16'], ['pad', 'u8'], ['recomputeActions', 'u8'], ['truncateSI', 'u8'],
  ['groups', 'u8'], ['firstSI', 'u16'], ['nSI', 'u16'], ['pad2', 'u16'],
]
export const SET_NAMES_FIELDS = [
  ['device', 'u16'], ['virtualMods', 'u16'], ['which', 'u32'],
  ['firstType', 'u8'], ['nTypes', 'u8'], ['firstKTLevel', 'u8'], ['nKTLevels', 'u8'],
  ['indicators', 'u32'], ['groupNames', 'u8'], ['nRadioGroups', 'u8'],
  ['firstKey', 'u8'], ['nKeys', 'u8'], ['nKeyAliases', 'u8'], ['pad', 'u8'],
  ['totalKTLevelNames', 'u16'],
]
export const GET_GEOMETRY_FIELDS = [['device', 'u16'], ['pad', 'u16'], ['name', 'u32']]
export const SET_GEOMETRY_FIELDS = [
  ['device', 'u16'], ['nShapes', 'u8'], ['nSections', 'u8'], ['name', 'u32'],
  ['widthMM', 'u16'], ['heightMM', 'u16'], ['nProperties', 'u16'], ['nColors', 'u16'],
  ['nDoodads', 'u16'], ['nKeyAliases', 'u16'], ['baseColor', 'u8'], ['labelColor', 'u8'],
  ['pad', 'u16'],
]
export const SET_DEVICE_INFO_FIELDS = [
  ['device', 'u16'], ['firstBtn', 'u8'], ['nBtns', 'u8'], ['change', 'u16'], ['nDeviceLedFBs', 'u16'],
]
export const SET_DEBUGGING_FIELDS = [
  ['msgLength', 'u16'], ['pad', 'u16'], ['affectFlags', 'u32'], ['flags', 'u32'],
  ['affectCtrls', 'u32'], ['ctrls', 'u32'],
]
export const GET_NAMED_FIELDS = [
  ['device', 'u16'], ['ledClass', 'u16'], ['ledID', 'u16'], ['pad', 'u16'], ['indicator', 'u32'],
]
export const SET_NAMED_FIELDS = [
  ['device', 'u16'], ['ledClass', 'u16'], ['ledID', 'u16'], ['pad', 'u16'], ['indicator', 'u32'],
  ['setState', 'u8'], ['on', 'u8'], ['setMap', 'u8'], ['createMap', 'u8'], ['pad2', 'u8'],
  ['flags', 'u8'], ['whichGroups', 'u8'], ['groups', 'u8'], ['whichMods', 'u8'], ['realMods', 'u8'],
  ['virtualMods', 'u16'], ['ctrls', 'u32'],
]

export const read_fields = (request, schema) =>
  Object.fromEntries(schema.map(([name, kind]) => [name, request[kind]()]))

export const align_request = (request) => {
  const pad = (4 - (request.position & 3)) & 3
  if (pad > 0 && request.remaining >= pad) request.skip(pad)
  return null
}

export const popcount = (value) => {
  let count = 0
  for (let bits = value & 0xffff; bits !== 0; bits &= bits - 1) count++
  return count
}
