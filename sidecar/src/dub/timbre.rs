use super::audio::WavReader;
use crate::tts::encode_wav_i16;
use crate::tts::native::{cstr, sys};
use serde::{Deserialize, Serialize};
use std::ffi::{c_char, c_void, CStr};
use std::fs;
use std::path::Path;
use std::ptr::{null, null_mut};

pub const WORKER_ARG: &str = "timbre-worker";
pub const RATE: u32 = 24_000;
pub const PACE: f64 = 2.5;
const TAG: &str = "KTIMBRE ";
const API: u32 = 17;
const LONGEST_VOICE: f64 = 10.0;
const LONGEST_LINE: f64 = 60.0;
const TOKEN: usize = RATE as usize / 25;
const MOST_HEARD: usize = 240 * TOKEN;
const LEAST_HEARD: usize = 150 * TOKEN;

const GET_MESSAGE: usize = 2;
const CREATE_ENV: usize = 3;
const CREATE_SESSION: usize = 7;
const RUN: usize = 9;
const CREATE_OPTIONS: usize = 10;
const SET_THREADS: usize = 24;
const CREATE_TENSOR: usize = 49;
const TENSOR_DATA: usize = 51;
const DIMENSION_COUNT: usize = 61;
const DIMENSIONS: usize = 62;
const TENSOR_SHAPE: usize = 65;
const CPU_MEMORY: usize = 69;
const FREE_STATUS: usize = 93;
const FREE_SESSION: usize = 95;
const FREE_VALUE: usize = 96;
const FREE_SHAPE: usize = 99;
const FLOATS: i32 = 1;
const INTEGERS: i32 = 7;

type Status = *mut c_void;
type Handle = *mut c_void;

#[repr(C)]
struct ApiBase {
    get_api: unsafe extern "system" fn(u32) -> *const *const c_void,
    version: unsafe extern "system" fn() -> *const c_char,
}

#[derive(Serialize, Deserialize)]
pub struct Job {
    pub voice: String,
    pub lines: Vec<(String, String)>,
}

#[derive(Clone)]
struct Tensor<T> {
    shape: Vec<i64>,
    data: Vec<T>,
}

struct Voice {
    tokens: Tensor<i64>,
    speaker: Tensor<f32>,
    features: Tensor<f32>,
}

#[derive(Clone, Copy)]
struct Runtime {
    api: *const *const c_void,
    env: Handle,
    options: Handle,
    memory: Handle,
}

struct Session {
    runtime: Runtime,
    handle: Handle,
}

struct Value {
    runtime: Runtime,
    handle: Handle,
}

macro_rules! call {
    ($runtime:expr, $index:expr, ($($kind:ty),*), $($value:expr),*) => {{
        let f: unsafe extern "system" fn($($kind),*) -> Status = std::mem::transmute(*$runtime.api.add($index));
        let status = f($($value),*);
        $runtime.check(status)
    }};
}

impl Runtime {
    unsafe fn open(library: &Path, threads: i32) -> Result<Self, String> {
        let library = sys::open_with_deps(library)?;
        let base: unsafe extern "system" fn() -> *const ApiBase = std::mem::transmute(sys::symbol(library, "OrtGetApiBase")?);
        let base = base();
        let api = ((*base).get_api)(API);
        if api.is_null() {
            return Err(format!("onnxruntime {} is too old", CStr::from_ptr(((*base).version)()).to_string_lossy()));
        }
        let mut runtime = Self { api, env: null_mut(), options: null_mut(), memory: null_mut() };
        let name = cstr("katydid")?;
        call!(runtime, CREATE_ENV, (i32, *const c_char, *mut Handle), 3, name.as_ptr(), &mut runtime.env)?;
        call!(runtime, CREATE_OPTIONS, (*mut Handle), &mut runtime.options)?;
        call!(runtime, SET_THREADS, (Handle, i32), runtime.options, threads.max(1))?;
        call!(runtime, CPU_MEMORY, (i32, i32, *mut Handle), 1, 0, &mut runtime.memory)?;
        Ok(runtime)
    }

    unsafe fn check(&self, status: Status) -> Result<(), String> {
        if status.is_null() {
            return Ok(());
        }
        let message: unsafe extern "system" fn(Status) -> *const c_char = std::mem::transmute(*self.api.add(GET_MESSAGE));
        let text = CStr::from_ptr(message(status)).to_string_lossy().into_owned();
        self.free(FREE_STATUS, status);
        Err(text)
    }

    unsafe fn free(&self, index: usize, handle: Handle) {
        let free: unsafe extern "system" fn(Handle) = std::mem::transmute(*self.api.add(index));
        free(handle);
    }

    unsafe fn session(self, model: &Path) -> Result<Session, String> {
        let mut handle = null_mut();
        #[cfg(windows)]
        let path: Vec<u16> = std::os::windows::ffi::OsStrExt::encode_wide(model.as_os_str()).chain(std::iter::once(0)).collect();
        #[cfg(not(windows))]
        let path = cstr(&model.to_string_lossy())?;
        let (env, options) = (self.env, self.options);
        call!(self, CREATE_SESSION, (Handle, *const c_void, Handle, *mut Handle), env, path.as_ptr().cast(), options, &mut handle)?;
        Ok(Session { runtime: self, handle })
    }

    unsafe fn value<T>(self, tensor: &Tensor<T>, kind: i32) -> Result<Value, String> {
        let mut handle = null_mut();
        call!(
            self,
            CREATE_TENSOR,
            (Handle, *mut c_void, usize, *const i64, usize, i32, *mut Handle),
            self.memory,
            tensor.data.as_ptr() as *mut c_void,
            std::mem::size_of_val(tensor.data.as_slice()),
            tensor.shape.as_ptr(),
            tensor.shape.len(),
            kind,
            &mut handle
        )?;
        Ok(Value { runtime: self, handle })
    }
}

impl Session {
    unsafe fn run<const N: usize>(&self, inputs: &[(&str, &Value)], outputs: [&str; N]) -> Result<[Value; N], String> {
        let names = inputs.iter().map(|(n, _)| cstr(n)).collect::<Result<Vec<_>, _>>()?;
        let names: Vec<*const c_char> = names.iter().map(|n| n.as_ptr()).collect();
        let values: Vec<Handle> = inputs.iter().map(|(_, v)| v.handle).collect();
        let wanted = outputs.iter().map(|n| cstr(n)).collect::<Result<Vec<_>, _>>()?;
        let wanted: Vec<*const c_char> = wanted.iter().map(|n| n.as_ptr()).collect();
        let mut made = [null_mut(); N];
        call!(
            self.runtime,
            RUN,
            (Handle, *const c_void, *const *const c_char, *const Handle, usize, *const *const c_char, usize, *mut Handle),
            self.handle,
            null(),
            names.as_ptr(),
            values.as_ptr(),
            values.len(),
            wanted.as_ptr(),
            N,
            made.as_mut_ptr()
        )?;
        Ok(made.map(|handle| Value { runtime: self.runtime, handle }))
    }
}

impl Value {
    unsafe fn read<T: Copy>(&self) -> Result<Tensor<T>, String> {
        let (mut shape, mut count, mut data) = (null_mut(), 0usize, null_mut());
        call!(self.runtime, TENSOR_SHAPE, (Handle, *mut Handle), self.handle, &mut shape)?;
        let counted = call!(self.runtime, DIMENSION_COUNT, (Handle, *mut usize), shape, &mut count);
        let mut sizes = vec![0i64; count];
        let sized = counted.and_then(|()| call!(self.runtime, DIMENSIONS, (Handle, *mut i64, usize), shape, sizes.as_mut_ptr(), count));
        self.runtime.free(FREE_SHAPE, shape);
        sized?;
        call!(self.runtime, TENSOR_DATA, (Handle, *mut *mut c_void), self.handle, &mut data)?;
        let length = sizes.iter().product::<i64>().max(0) as usize;
        let data = if length == 0 { Vec::new() } else { std::slice::from_raw_parts(data as *const T, length).to_vec() };
        Ok(Tensor { shape: sizes, data })
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        unsafe { self.runtime.free(FREE_SESSION, self.handle) }
    }
}

impl Drop for Value {
    fn drop(&mut self) {
        unsafe { self.runtime.free(FREE_VALUE, self.handle) }
    }
}

struct Converter {
    runtime: Runtime,
    encoder: Session,
    decoder: Session,
}

impl Converter {
    fn study(&self, data: Vec<f32>) -> Result<Voice, String> {
        let sound = Tensor { shape: vec![1, data.len() as i64], data };
        unsafe {
            let sound = self.runtime.value(&sound, FLOATS)?;
            let [tokens, speaker, features] = self.encoder.run(&[("audio_values", &sound)], ["audio_tokens", "speaker_embeddings", "speaker_features"])?;
            Ok(Voice { tokens: tokens.read()?, speaker: speaker.read()?, features: features.read()? })
        }
    }

    fn convert(&self, voice: &Voice, sound: &[f32]) -> Result<Vec<f32>, String> {
        let mut tokens = voice.tokens.clone();
        for piece in pieces(sound) {
            tokens.data.extend(self.study(piece)?.tokens.data);
        }
        tokens.shape = vec![1, tokens.data.len() as i64];
        let mut made = unsafe {
            let tokens = self.runtime.value(&tokens, INTEGERS)?;
            let speaker = self.runtime.value(&voice.speaker, FLOATS)?;
            let features = self.runtime.value(&voice.features, FLOATS)?;
            let inputs = [("speech_tokens", &tokens), ("speaker_embeddings", &speaker), ("speaker_features", &features)];
            let [sound] = self.decoder.run(&inputs, ["waveform"])?;
            sound.read::<f32>()?.data
        };
        if made.len() + 3 * TOKEN < sound.len() {
            return Err(format!("{} of {} samples converted", made.len(), sound.len()));
        }
        made.truncate(sound.len());
        Ok(made)
    }
}

fn load(path: &str, longest: f64) -> Result<Vec<f32>, String> {
    let mut wav = WavReader::open(Path::new(path))?;
    if wav.rate != RATE {
        return Err(format!("{path}: {} Hz instead of {RATE}", wav.rate));
    }
    let seconds = wav.seconds().min(longest);
    wav.read_mono(0.0, seconds)
}

fn pieces(sound: &[f32]) -> Vec<Vec<f32>> {
    let mut out = Vec::new();
    let mut rest = sound;
    while rest.len() > MOST_HEARD {
        let energy = |n: usize| rest[n * TOKEN..(n + 1) * TOKEN].iter().map(|x| x * x).sum::<f32>();
        let cut = (LEAST_HEARD / TOKEN..(MOST_HEARD / TOKEN).min(rest.len() / TOKEN - 25)).min_by(|&a, &b| energy(a).total_cmp(&energy(b))).unwrap_or(0) * TOKEN;
        out.push(rest[..cut].to_vec());
        rest = &rest[cut..];
    }
    let mut last = rest.to_vec();
    last.resize(last.len().div_ceil(TOKEN) * TOKEN, 0.0);
    out.push(last);
    out
}

pub fn run_worker(args: &[String]) -> i32 {
    match work(args) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

fn work(args: &[String]) -> Result<(), String> {
    let [library, encoder, decoder, threads, jobs] = args else { return Err("wrong arguments".into()) };
    let jobs: Vec<Job> = serde_json::from_str(&fs::read_to_string(jobs).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    let converter = unsafe {
        let runtime = Runtime::open(Path::new(library), threads.parse().unwrap_or(2))?;
        Converter { runtime, encoder: runtime.session(Path::new(encoder))?, decoder: runtime.session(Path::new(decoder))? }
    };
    for job in jobs {
        let voice = converter.study(load(&job.voice, LONGEST_VOICE)?)?;
        for (from, to) in job.lines {
            match load(&from, LONGEST_LINE).and_then(|sound| converter.convert(&voice, &sound)) {
                Ok(sound) => {
                    let partial = format!("{to}.part");
                    fs::write(&partial, encode_wav_i16(&sound, RATE)).and_then(|_| fs::rename(&partial, &to)).map_err(|e| e.to_string())?;
                    println!("{TAG}{to}");
                }
                Err(e) => eprintln!("{from}: {e}"),
            }
        }
    }
    Ok(())
}

pub fn finished(line: &str) -> Option<&str> {
    line.strip_prefix(TAG)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_line_is_heard_in_pieces_cut_where_it_is_quiet() {
        assert_eq!(pieces(&[0.1; 1000]).iter().map(Vec::len).collect::<Vec<_>>(), [2 * TOKEN]);
        let mut sound = vec![0.3; 300 * TOKEN + 10];
        sound[200 * TOKEN..201 * TOKEN].fill(0.0);
        let cut = pieces(&sound);
        assert_eq!(cut.iter().map(Vec::len).collect::<Vec<_>>(), [200 * TOKEN, 101 * TOKEN]);
        assert!(cut.iter().all(|p| p.len() <= MOST_HEARD));
        assert_eq!(finished("KTIMBRE a.wav"), Some("a.wav"));
    }
}
