use std::io;

use rt_plugin::abi::{Arg, Args, Out, Ret};

use crate::{AudioContext, NodeId, Waveform};

use super::ops::planar_buffer;
use super::state::{
    invalid, register_node, resolve_node, unknown, with_audio, with_context, ParamRef,
};
use super::{boolean, number, unit};

pub(super) unsafe extern "C" fn audio_gain_new(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    number(&mut out, gain_new(args.u32(0)));
}

pub(super) unsafe extern "C" fn audio_oscillator_new(
    args: *const Arg,
    count: usize,
    out: *mut Out,
) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    number(&mut out, oscillator_new(args.u32(0), args.u32(1)));
}

pub(super) unsafe extern "C" fn audio_buffer_source_new(
    args: *const Arg,
    count: usize,
    out: *mut Out,
) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    number(&mut out, buffer_source_new(args.u32(0)));
}

pub(super) unsafe extern "C" fn audio_destination_new(
    args: *const Arg,
    count: usize,
    out: *mut Out,
) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    number(&mut out, destination_new(args.u32(0)));
}

pub(super) unsafe extern "C" fn audio_node_param(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    number(&mut out, node_param(args.u32(0), args.u32(1)));
}

pub(super) unsafe extern "C" fn audio_oscillator_type(
    args: *const Arg,
    count: usize,
    out: *mut Out,
) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    unit(&mut out, oscillator_type(args.u32(0), args.u32(1)));
}

pub(super) unsafe extern "C" fn audio_oscillator_start(
    args: *const Arg,
    count: usize,
    out: *mut Out,
) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    unit(
        &mut out,
        with_node(args.u32(0), |context, node| {
            context.oscillator_start(node, args.f64(1))
        }),
    );
}

pub(super) unsafe extern "C" fn audio_oscillator_stop(
    args: *const Arg,
    count: usize,
    out: *mut Out,
) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    unit(
        &mut out,
        with_node(args.u32(0), |context, node| {
            context.oscillator_stop(node, args.f64(1))
        }),
    );
}

pub(super) unsafe extern "C" fn audio_buffer_source_set_buffer(
    args: *const Arg,
    count: usize,
    out: *mut Out,
) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    unit(
        &mut out,
        buffer_source_set_buffer(
            args.u32(0),
            args.u32(1),
            args.u32(2),
            args.f64(3),
            args.bytes(4),
        ),
    );
}

pub(super) unsafe extern "C" fn audio_buffer_source_loop(
    args: *const Arg,
    count: usize,
    out: *mut Out,
) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    unit(
        &mut out,
        with_node(args.u32(0), |context, node| {
            context.set_buffer_source_loop(node, args.bool(1))
        }),
    );
}

pub(super) unsafe extern "C" fn audio_buffer_source_start(
    args: *const Arg,
    count: usize,
    out: *mut Out,
) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    unit(
        &mut out,
        with_node(args.u32(0), |context, node| {
            context.buffer_source_start(node, args.f64(1))
        }),
    );
}

pub(super) unsafe extern "C" fn audio_buffer_source_stop(
    args: *const Arg,
    count: usize,
    out: *mut Out,
) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    unit(
        &mut out,
        with_node(args.u32(0), |context, node| {
            context.buffer_source_stop(node, args.f64(1))
        }),
    );
}

pub(super) unsafe extern "C" fn audio_connect(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    boolean(&mut out, connect(args.u32(0), args.u32(1)));
}

fn gain_new(context: u32) -> Result<u32, io::Error> {
    create_node(context, AudioContext::create_gain)
}

fn oscillator_new(context: u32, waveform: u32) -> Result<u32, io::Error> {
    let waveform = Waveform::from_index(waveform).ok_or_else(|| invalid("unknown waveform"))?;
    create_node(context, |context| context.create_oscillator(waveform))
}

fn buffer_source_new(context: u32) -> Result<u32, io::Error> {
    create_node(context, AudioContext::create_buffer_source)
}

fn destination_new(context: u32) -> Result<u32, io::Error> {
    create_node(context, AudioContext::destination)
}

fn node_param(node: u32, which: u32) -> Result<u32, io::Error> {
    with_audio(|state| {
        let reference = resolve_node(state, node)?;
        let param = state
            .contexts
            .get(&reference.context)
            .and_then(|context| context.param(reference.node, which))
            .ok_or_else(|| invalid("node has no such AudioParam"))?;
        let handle = state.alloc();
        state.params.insert(
            handle,
            ParamRef {
                context: reference.context,
                param,
            },
        );
        Ok(handle)
    })
}

fn oscillator_type(node: u32, waveform: u32) -> Result<(), io::Error> {
    let waveform = Waveform::from_index(waveform).ok_or_else(|| invalid("unknown waveform"))?;
    with_node(node, |context, node| {
        context.set_oscillator_waveform(node, waveform)
    })
}

fn buffer_source_set_buffer(
    node: u32,
    channels: u32,
    length: u32,
    sample_rate: f64,
    data: &[u8],
) -> Result<(), io::Error> {
    let buffer = planar_buffer(channels as usize, length as usize, sample_rate, data)?;
    with_node(node, |context, node| {
        context.set_buffer_source_buffer(node, buffer)
    })
}

fn connect(source: u32, target: u32) -> Result<bool, io::Error> {
    with_audio(|state| {
        let source = resolve_node(state, source)?;
        let target = resolve_node(state, target)?;
        if source.context != target.context {
            return Err(invalid(
                "cannot connect nodes from different audio contexts",
            ));
        }
        let context = state
            .contexts
            .get(&source.context)
            .ok_or_else(|| unknown("audio context", source.context))?;
        Ok(context.connect(source.node, target.node))
    })
}

fn create_node(context: u32, make: impl FnOnce(&AudioContext) -> NodeId) -> Result<u32, io::Error> {
    with_audio(|state| {
        let node = {
            let found = state
                .contexts
                .get(&context)
                .ok_or_else(|| unknown("audio context", context))?;
            make(found)
        };
        Ok(register_node(state, context, node))
    })
}

fn with_node(
    node: u32,
    apply: impl FnOnce(&AudioContext, NodeId) -> bool,
) -> Result<(), io::Error> {
    with_audio(|state| {
        let reference = resolve_node(state, node)?;
        with_context(state, reference.context, |context| {
            apply(context, reference.node)
        })
    })
}
