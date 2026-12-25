// The extension set the engine ships. A consumer narrows it by passing its own
// `modules` and `advertised` gate to `install_extensions`.

import { extension as bigreq } from './bigreq.js'
import { extension as xfixes } from './xfixes.js'
import { extension as damage } from './damage.js'
import { extension as xinput } from './xinput.js'
import { extension as dri3 } from './dri3.js'
import { extension as render } from './render.js'
import { extension as present } from './present.js'
import { extension as shape } from './shape.js'
import { extension as composite } from './composite.js'
import { extension as randr } from './randr.js'
import { extension as mitshm } from './mitshm.js'
import { extension as sync } from './sync.js'
import { extension as xkb } from './xkb.js'
import { extension as glx } from './glx.js'
import { extension as xtest } from './xtest.js'
import { extension as xcmisc } from './xcmisc.js'
import { extension as xinerama } from './xinerama.js'
import { extension as xres } from './xres.js'
import { extension as vidmode } from './vidmode.js'

export const MODULES = [
  bigreq, xfixes, damage, xinput, dri3, render, present, shape,
  composite, randr, mitshm, sync, xkb, glx, xtest, xcmisc, xinerama, xres, vidmode,
]
