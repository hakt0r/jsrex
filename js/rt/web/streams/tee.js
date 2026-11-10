// `ReadableStream.prototype.tee()`. Two algorithms: non-byte streams share each
// chunk object between the branches (`ReadableStreamDefaultTee`), while byte
// streams copy each chunk and hand the branches byte controllers so both remain
// BYOB-capable (`ReadableByteStreamTee`). Installed at boot by `engine/boot.rs`,
// before `pipe.js`, which wires the method onto the class.
function installTee(globalThis) {
  const { noop, streamCancel } = globalThis.__streams

  const cloneAsUint8Array = (chunk) => new Uint8Array(chunk)

  const tee = (stream) => (stream._isByte ? teeByte(stream) : teeDefault(stream))

  const teeDefault = (stream) => {
    const reader = stream.getReader()
    let reading = false
    let readAgain = false
    let canceled1 = false
    let canceled2 = false
    let reason1
    let reason2
    let branch1
    let branch2
    const { promise: cancelPromise, resolve: resolveCancel } = Promise.withResolvers()
    cancelPromise.catch(noop)

    const pull = () => {
      if (reading) {
        readAgain = true
        return Promise.resolve()
      }
      reading = true
      reader._read({
        chunk: (chunk) => queueMicrotask(() => distribute(chunk)),
        close: () => {
          reading = false
          if (!canceled1) branch1._controller.close()
          if (!canceled2) branch2._controller.close()
          if (!canceled1 || !canceled2) resolveCancel()
        },
        error: () => {
          reading = false
        },
      })
      return Promise.resolve()
    }

    const distribute = (chunk) => {
      readAgain = false
      if (!canceled1) branch1._controller.enqueue(chunk)
      if (!canceled2) branch2._controller.enqueue(chunk)
      reading = false
      if (readAgain) pull()
    }

    const cancelBranch = () => {
      if (canceled1 && canceled2) streamCancel(stream, [reason1, reason2]).then(resolveCancel, resolveCancel)
      return cancelPromise
    }

    branch1 = new globalThis.__streams.ReadableStream({
      pull,
      cancel: (reason) => {
        canceled1 = true
        reason1 = reason
        return cancelBranch()
      },
    })
    branch2 = new globalThis.__streams.ReadableStream({
      pull,
      cancel: (reason) => {
        canceled2 = true
        reason2 = reason
        return cancelBranch()
      },
    })

    reader._closed.promise.catch((error) => {
      branch1._controller.error(error)
      branch2._controller.error(error)
      if (!canceled1 || !canceled2) resolveCancel()
    })
    return [branch1, branch2]
  }

  const teeByte = (stream) => {
    let reader = stream.getReader()
    let reading = false
    let readAgainForBranch1 = false
    let readAgainForBranch2 = false
    let canceled1 = false
    let canceled2 = false
    let reason1
    let reason2
    let branch1
    let branch2
    const { promise: cancelPromise, resolve: resolveCancel } = Promise.withResolvers()
    cancelPromise.catch(noop)

    const forwardReaderError = (thisReader) => {
      thisReader._closed.promise.catch((reason) => {
        if (thisReader !== reader) return
        branch1._controller.error(reason)
        branch2._controller.error(reason)
        if (!canceled1 || !canceled2) resolveCancel()
      })
    }

    const pullWithDefaultReader = () => {
      if (reader._kind === 'byob') {
        reader.releaseLock()
        reader = stream.getReader()
        forwardReaderError(reader)
      }
      reader._read({
        chunk: (chunk) => queueMicrotask(() => distributeDefault(chunk)),
        close: () => closeDefault(),
        error: () => {
          reading = false
        },
      })
    }

    const closeDefault = () => {
      readAgainForBranch1 = false
      readAgainForBranch2 = false
      if (!canceled1) branch1._controller.close()
      if (!canceled2) branch2._controller.close()
      if (branch1._controller._pendingPullIntos.length > 0) branch1._controller._respond(0)
      if (branch2._controller._pendingPullIntos.length > 0) branch2._controller._respond(0)
      if (!canceled1 || !canceled2) resolveCancel()
    }

    const distributeDefault = (chunk) => {
      readAgainForBranch1 = false
      readAgainForBranch2 = false
      let chunk2 = chunk
      if (!canceled1 && !canceled2) chunk2 = cloneAsUint8Array(chunk)
      if (!canceled1) branch1._controller.enqueue(chunk)
      if (!canceled2) branch2._controller.enqueue(chunk2)
      reading = false
      if (readAgainForBranch1) pull1()
      else if (readAgainForBranch2) pull2()
    }

    const pullWithBYOBReader = (view, forBranch2) => {
      if (reader._kind === 'default') {
        reader.releaseLock()
        reader = stream.getReader({ mode: 'byob' })
        forwardReaderError(reader)
      }
      const byobBranch = forBranch2 ? branch2 : branch1
      const otherBranch = forBranch2 ? branch1 : branch2
      const request = {
        chunk: (chunk) => queueMicrotask(() => distributeByob(chunk, byobBranch, otherBranch, forBranch2)),
        close: (chunk) => closeByob(chunk, byobBranch, otherBranch, forBranch2),
        error: () => {
          reading = false
        },
      }
      const source = reader._stream
      source._disturbed = true
      if (source._state === 'errored') request.error(source._storedError)
      else source._controller._pullInto(view, 1, request)
    }

    const distributeByob = (chunk, byobBranch, otherBranch, forBranch2) => {
      readAgainForBranch1 = false
      readAgainForBranch2 = false
      const byobCanceled = forBranch2 ? canceled2 : canceled1
      const otherCanceled = forBranch2 ? canceled1 : canceled2
      if (!otherCanceled) {
        const clonedChunk = cloneAsUint8Array(chunk)
        if (!byobCanceled) byobBranch._controller._respondWithNewView(chunk)
        otherBranch._controller.enqueue(clonedChunk)
      } else if (!byobCanceled) {
        byobBranch._controller._respondWithNewView(chunk)
      }
      reading = false
      if (readAgainForBranch1) pull1()
      else if (readAgainForBranch2) pull2()
    }

    const closeByob = (chunk, byobBranch, otherBranch, forBranch2) => {
      readAgainForBranch1 = false
      readAgainForBranch2 = false
      const byobCanceled = forBranch2 ? canceled2 : canceled1
      const otherCanceled = forBranch2 ? canceled1 : canceled2
      if (!byobCanceled) byobBranch._controller.close()
      if (!otherCanceled) otherBranch._controller.close()
      if (chunk !== undefined) {
        if (!byobCanceled) byobBranch._controller._respondWithNewView(chunk)
        if (!otherCanceled && otherBranch._controller._pendingPullIntos.length > 0) otherBranch._controller._respond(0)
      }
      if (!byobCanceled || !otherCanceled) resolveCancel()
    }

    const pull1 = () => {
      if (reading) {
        readAgainForBranch1 = true
        return Promise.resolve()
      }
      reading = true
      const request = branch1._controller.byobRequest
      if (request === null) pullWithDefaultReader()
      else pullWithBYOBReader(request.view, false)
      return Promise.resolve()
    }

    const pull2 = () => {
      if (reading) {
        readAgainForBranch2 = true
        return Promise.resolve()
      }
      reading = true
      const request = branch2._controller.byobRequest
      if (request === null) pullWithDefaultReader()
      else pullWithBYOBReader(request.view, true)
      return Promise.resolve()
    }

    const cancelBranch = () => {
      if (canceled1 && canceled2) streamCancel(stream, [reason1, reason2]).then(resolveCancel, resolveCancel)
      return cancelPromise
    }

    branch1 = new globalThis.__streams.ReadableStream({
      type: 'bytes',
      pull: pull1,
      cancel: (reason) => {
        canceled1 = true
        reason1 = reason
        return cancelBranch()
      },
    })
    branch2 = new globalThis.__streams.ReadableStream({
      type: 'bytes',
      pull: pull2,
      cancel: (reason) => {
        canceled2 = true
        reason2 = reason
        return cancelBranch()
      },
    })
    forwardReaderError(reader)
    return [branch1, branch2]
  }

  globalThis.__streams.tee = tee
}
installTee(globalThis)
