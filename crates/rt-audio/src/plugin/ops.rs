use std::io;

use rt_plugin::abi::{Arg, Args, Out, Ret};

use crate::{AudioBuffer, AudioContext, ParamId};

use super::state::{insert_context, invalid, resolve_param, unknown, with_audio};
use super::{binary, float, number, text, unit};

pub(super) unsafe extern "C" fn audio_context_new(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    number(&mut out, context_new(args.f64(0), args.u32(1)));
}

pub(super) unsafe extern "C" fn audio_offline_new(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    number(&mut out, offline_new(args.u32(0), args.u32(1), args.f64(2)));
}

pub(super) unsafe extern "C" fn audio_context_state(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    text(&mut out, context_state(args.u32(0)));
}

pub(super) unsafe extern "C" fn audio_context_time(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    float(&mut out, context_time(args.u32(0)));
}

pub(super) unsafe extern "C" fn audio_context_resume(
    args: *const Arg,
    count: usize,
    out: *mut Out,
) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    unit(&mut out, context_resume(args.u32(0)));
}

pub(super) unsafe extern "C" fn audio_context_suspend(
    args: *const Arg,
    count: usize,
    out: *mut Out,
) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    unit(&mut out, context_suspend(args.u32(0)));
}

pub(super) unsafe extern "C" fn audio_context_close(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    unit(&mut out, context_close(args.u32(0)));
}

pub(super) unsafe extern "C" fn audio_offline_render(
    args: *const Arg,
    count: usize,
    out: *mut Out,
) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    binary(&mut out, offline_render(args.u32(0)));
}

pub(super) unsafe extern "C" fn audio_param_value(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    float(&mut out, param_value(args.u32(0)));
}

pub(super) unsafe extern "C" fn audio_param_set_value(
    args: *const Arg,
    count: usize,
    out: *mut Out,
) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    unit(
        &mut out,
        update_param(args.u32(0), |context, param| {
            context.set_param_value(param, args.f64(1))
        }),
    );
}

pub(super) unsafe extern "C" fn audio_param_set_value_at_time(
    args: *const Arg,
    count: usize,
    out: *mut Out,
) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    unit(
        &mut out,
        update_param(args.u32(0), |context, param| {
            context.set_value_at_time(param, args.f64(1), args.f64(2))
        }),
    );
}

pub(super) unsafe extern "C" fn audio_param_linear_ramp(
    args: *const Arg,
    count: usize,
    out: *mut Out,
) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    unit(
        &mut out,
        update_param(args.u32(0), |context, param| {
            context.linear_ramp_to_value_at_time(param, args.f64(1), args.f64(2))
        }),
    );
}

pub(super) unsafe extern "C" fn audio_param_cancel(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    unit(
        &mut out,
        update_param(args.u32(0), |context, param| {
            context.cancel_scheduled_values(param, args.f64(1))
        }),
    );
}

fn context_new(sample_rate: f64, channels: u32) -> Result<u32, io::Error> {
    let context = AudioContext::live(sample_rate, channels as usize)?;
    Ok(with_audio(|state| insert_context(state, context)))
}

fn offline_new(channels: u32, length: u32, sample_rate: f64) -> Result<u32, io::Error> {
    let context = AudioContext::offline(channels as usize, length as usize, sample_rate)?;
    Ok(with_audio(|state| insert_context(state, context)))
}

fn context_state(context: u32) -> Result<String, io::Error> {
    with_audio(|state| {
        let context = state
            .contexts
            .get(&context)
            .ok_or_else(|| unknown("audio context", context))?;
        Ok(context.state().as_str().to_string())
    })
}

fn context_time(context: u32) -> Result<f64, io::Error> {
    with_audio(|state| {
        let context = state
            .contexts
            .get(&context)
            .ok_or_else(|| unknown("audio context", context))?;
        Ok(context.current_time())
    })
}

fn context_resume(context: u32) -> Result<(), io::Error> {
    with_audio(|state| {
        state
            .contexts
            .get_mut(&context)
            .ok_or_else(|| unknown("audio context", context))?
            .resume()
    })
}

fn context_suspend(context: u32) -> Result<(), io::Error> {
    with_audio(|state| {
        state
            .contexts
            .get_mut(&context)
            .ok_or_else(|| unknown("audio context", context))?
            .suspend()
    })
}

fn context_close(context: u32) -> Result<(), io::Error> {
    with_audio(|state| {
        state
            .contexts
            .get_mut(&context)
            .ok_or_else(|| unknown("audio context", context))?
            .close()
    })
}

fn offline_render(context: u32) -> Result<Vec<u8>, io::Error> {
    with_audio(|state| {
        let context = state
            .contexts
            .get_mut(&context)
            .ok_or_else(|| unknown("audio context", context))?;
        let buffer = context.start_rendering()?;
        Ok(planar_bytes(&buffer))
    })
}

fn param_value(param: u32) -> Result<f64, io::Error> {
    with_audio(|state| {
        let reference = resolve_param(state, param)?;
        state
            .contexts
            .get(&reference.context)
            .and_then(|context| context.param_value(reference.param))
            .ok_or_else(|| unknown("audio param", param))
    })
}

fn update_param(
    param: u32,
    apply: impl FnOnce(&AudioContext, ParamId) -> bool,
) -> Result<(), io::Error> {
    with_audio(|state| {
        let reference = resolve_param(state, param)?;
        let context = state
            .contexts
            .get(&reference.context)
            .ok_or_else(|| unknown("audio context", reference.context))?;
        if apply(context, reference.param) {
            Ok(())
        } else {
            Err(unknown("audio param", param))
        }
    })
}

pub(crate) fn planar_buffer(
    channels: usize,
    length: usize,
    sample_rate: f64,
    data: &[u8],
) -> Result<AudioBuffer, io::Error> {
    let size = channels
        .checked_mul(length)
        .and_then(|samples| samples.checked_mul(4))
        .ok_or_else(|| invalid("audio buffer dimensions overflow"))?;
    if data.len() != size {
        return Err(invalid("audio buffer payload has the wrong size"));
    }
    let mut planar = Vec::with_capacity(channels);
    for channel in 0..channels {
        let start = channel * length * 4;
        let mut samples = Vec::with_capacity(length);
        for chunk in data[start..start + length * 4].as_chunks::<4>().0 {
            samples.push(f32::from_le_bytes(*chunk));
        }
        planar.push(samples);
    }
    AudioBuffer::from_planar(planar, sample_rate)
}

fn planar_bytes(buffer: &AudioBuffer) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(buffer.length() * buffer.number_of_channels() * 4);
    for channel in buffer.channels() {
        for sample in channel {
            bytes.extend_from_slice(&sample.to_le_bytes());
        }
    }
    bytes
}
