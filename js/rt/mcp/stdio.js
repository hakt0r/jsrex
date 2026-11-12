import { Command } from '../process.js'

const CAT = ['-c', 'exec cat']

export const input = () => {
  const child = new Command('/bin/sh', {
    args: CAT,
    stdin: 'inherit',
    stdout: 'piped',
    stderr: 'inherit',
  }).spawn()
  return { child, lines: child.stdout.lines() }
}

export const write = (message) => console.log(JSON.stringify(message))
