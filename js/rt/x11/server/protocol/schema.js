// Declarative request schema for the core requests dominux implements.
// This is data for validation and fixtures, not a parser.

import { CORE } from './opcodes.js'

const request = (name, fields) =>
  Object.freeze({
    name,
    opcode: CORE[name],
    fields: Object.freeze(fields.map(([field, type]) => Object.freeze([field, type]))),
  })

export const SCHEMA = Object.freeze([
  request('CreateWindow', [['wid', 'WINDOW'], ['parent', 'WINDOW'], ['x', 'INT16'], ['y', 'INT16'], ['width', 'CARD16'], ['height', 'CARD16'], ['borderWidth', 'CARD16'], ['class', 'CARD16'], ['visual', 'VISUALID'], ['valueMask', 'CARD32'], ['valueList', 'LIST(CARD32)']]),
  request('ChangeWindowAttributes', [['window', 'WINDOW'], ['valueMask', 'CARD32'], ['valueList', 'LIST(CARD32)']]),
  request('GetWindowAttributes', [['window', 'WINDOW']]),
  request('DestroyWindow', [['window', 'WINDOW']]),
  request('MapWindow', [['window', 'WINDOW']]),
  request('UnmapWindow', [['window', 'WINDOW']]),
  request('ConfigureWindow', [['window', 'WINDOW'], ['valueMask', 'CARD16'], ['pad', 'PAD(2)'], ['valueList', 'LIST(CARD32)']]),
  request('GetGeometry', [['drawable', 'DRAWABLE']]),
  request('QueryTree', [['window', 'WINDOW']]),
  request('InternAtom', [['onlyIfExists', 'BOOL'], ['name', 'STRING8(2)']]),
  request('GetAtomName', [['atom', 'ATOM']]),
  request('ChangeProperty', [['mode', 'CARD8'], ['window', 'WINDOW'], ['property', 'ATOM'], ['type', 'ATOM'], ['format', 'CARD8'], ['pad', 'PAD(3)'], ['data', 'LIST(CARD8)']]),
  request('DeleteProperty', [['window', 'WINDOW'], ['property', 'ATOM']]),
  request('GetProperty', [['delete', 'BOOL'], ['window', 'WINDOW'], ['property', 'ATOM'], ['type', 'ATOM'], ['longOffset', 'CARD32'], ['longLength', 'CARD32']]),
  request('ListProperties', [['window', 'WINDOW']]),
  request('SetSelectionOwner', [['owner', 'WINDOW'], ['selection', 'ATOM'], ['time', 'CARD32']]),
  request('GetSelectionOwner', [['selection', 'ATOM']]),
  request('ConvertSelection', [['requestor', 'WINDOW'], ['selection', 'ATOM'], ['target', 'ATOM'], ['property', 'ATOM'], ['time', 'CARD32']]),
  request('SendEvent', [['propagate', 'BOOL'], ['destination', 'WINDOW'], ['eventMask', 'CARD32'], ['event', 'LIST(CARD8)']]),
  request('QueryPointer', [['window', 'WINDOW']]),
  request('TranslateCoordinates', [['srcWindow', 'WINDOW'], ['dstWindow', 'WINDOW'], ['srcX', 'INT16'], ['srcY', 'INT16']]),
  request('WarpPointer', [['srcWindow', 'WINDOW'], ['dstWindow', 'WINDOW'], ['srcX', 'INT16'], ['srcY', 'INT16'], ['srcWidth', 'CARD16'], ['srcHeight', 'CARD16'], ['dstX', 'INT16'], ['dstY', 'INT16']]),
  request('SetInputFocus', [['revertTo', 'CARD8'], ['focus', 'WINDOW'], ['time', 'CARD32']]),
  request('GetInputFocus', []),
  request('OpenFont', [['fid', 'FONT'], ['name', 'STRING8(2)']]),
  request('CloseFont', [['font', 'FONT']]),
  request('CreatePixmap', [['depth', 'CARD8'], ['pid', 'PIXMAP'], ['drawable', 'DRAWABLE'], ['width', 'CARD16'], ['height', 'CARD16']]),
  request('FreePixmap', [['pixmap', 'PIXMAP']]),
  request('CreateGC', [['cid', 'GC'], ['drawable', 'DRAWABLE'], ['valueMask', 'CARD32'], ['valueList', 'LIST(CARD32)']]),
  request('ChangeGC', [['gc', 'GC'], ['valueMask', 'CARD32'], ['valueList', 'LIST(CARD32)']]),
  request('FreeGC', [['gc', 'GC']]),
  request('ClearArea', [['window', 'WINDOW'], ['x', 'INT16'], ['y', 'INT16'], ['width', 'CARD16'], ['height', 'CARD16'], ['exposures', 'BOOL']]),
  request('CopyArea', [['srcDrawable', 'DRAWABLE'], ['dstDrawable', 'DRAWABLE'], ['gc', 'GC'], ['srcX', 'INT16'], ['srcY', 'INT16'], ['dstX', 'INT16'], ['dstY', 'INT16'], ['width', 'CARD16'], ['height', 'CARD16']]),
  request('PolyPoint', [['coordinateMode', 'CARD8'], ['drawable', 'DRAWABLE'], ['gc', 'GC'], ['points', 'LIST(INT16)']]),
  request('PolyLine', [['coordinateMode', 'CARD8'], ['drawable', 'DRAWABLE'], ['gc', 'GC'], ['points', 'LIST(INT16)']]),
  request('PolySegment', [['drawable', 'DRAWABLE'], ['gc', 'GC'], ['segments', 'LIST(INT16)']]),
  request('PolyRectangle', [['drawable', 'DRAWABLE'], ['gc', 'GC'], ['rectangles', 'LIST(INT16)']]),
  request('PolyArc', [['drawable', 'DRAWABLE'], ['gc', 'GC'], ['arcs', 'LIST(INT16)']]),
  request('FillPoly', [['drawable', 'DRAWABLE'], ['gc', 'GC'], ['shape', 'CARD8'], ['coordinateMode', 'CARD8'], ['points', 'LIST(INT16)']]),
  request('PolyFillRectangle', [['drawable', 'DRAWABLE'], ['gc', 'GC'], ['rectangles', 'LIST(INT16)']]),
  request('PolyFillArc', [['drawable', 'DRAWABLE'], ['gc', 'GC'], ['arcs', 'LIST(INT16)']]),
  request('PutImage', [['format', 'CARD8'], ['drawable', 'DRAWABLE'], ['gc', 'GC'], ['width', 'CARD16'], ['height', 'CARD16'], ['dstX', 'INT16'], ['dstY', 'INT16'], ['leftPad', 'CARD8'], ['depth', 'CARD8'], ['pad', 'PAD(2)'], ['data', 'LIST(CARD8)']]),
  request('GetImage', [['format', 'CARD8'], ['drawable', 'DRAWABLE'], ['x', 'INT16'], ['y', 'INT16'], ['width', 'CARD16'], ['height', 'CARD16'], ['planeMask', 'CARD32']]),
  request('CreateColormap', [['alloc', 'CARD8'], ['mid', 'COLORMAP'], ['window', 'WINDOW'], ['visual', 'VISUALID']]),
  request('FreeColormap', [['colormap', 'COLORMAP']]),
  request('AllocColor', [['colormap', 'COLORMAP'], ['red', 'CARD16'], ['green', 'CARD16'], ['blue', 'CARD16'], ['pad', 'PAD(2)']]),
  request('QueryExtension', [['name', 'STRING8(2)']]),
  request('ListExtensions', []),
  request('GetKeyboardMapping', [['firstKeycode', 'CARD8'], ['count', 'CARD8'], ['pad', 'PAD(2)']]),
  request('Bell', [['percent', 'CARD8']]),
  request('NoOperation', []),
])

export const SCHEMA_BY_NAME = Object.freeze(
  SCHEMA.reduce((table, entry) => ({ ...table, [entry.name]: entry }), {}),
)

export const FIELD_TYPES = Object.freeze([
  'CARD8', 'CARD16', 'INT16', 'CARD32', 'INT32',
  'WINDOW', 'PIXMAP', 'DRAWABLE', 'GC', 'COLORMAP', 'CURSOR', 'FONT',
  'ATOM', 'VISUALID', 'BOOL',
])
