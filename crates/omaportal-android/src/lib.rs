//! What the iPad app does with C, for Kotlin. See Core.kt.
use jni::{
    Env, EnvUnowned, JValue, JavaVM,
    errors::{Error, Result, ThrowRuntimeExAndDefault},
    jni_mangle, jni_sig, jni_str,
    objects::{Global, JByteArray, JObject, JString},
    strings::JNIString,
    sys::{jboolean, jint, jlong},
};
use omaportal_ipad::{
    session::{Event, Session},
    ssh::{self, Machine},
};
use std::{fmt::Display, sync::Arc};

/// Kotlin gets the words of an error as they are.
fn failed<T>(env: &mut Env, why: impl Display) -> Result<T> {
    env.throw_new(
        jni_str!("java/io/IOException"),
        JNIString::from(format!("{why:#}")),
    )?;
    Err(Error::JavaException)
}
fn machine(env: &mut Env, text: &JString) -> Result<Machine> {
    let text = text.try_to_string(env)?;
    serde_json::from_str(&text).or_else(|e| failed(env, e))
}
/// Of what `open` has returned, which lives until `close`.
fn session<'a>(session: jlong) -> &'a Session {
    unsafe { &*(session as *const Session) }
}
fn hear(env: &Env, listener: &JObject, e: Event) {
    let heard = env.with_local_frame(8, |env| -> Result<()> {
        let data = env.byte_array_from_slice(e.data)?;
        let args = [
            JValue::Int(e.kind as jint),
            JValue::Long(e.id as jlong),
            JValue::Long(e.geometry as jlong),
            JValue::Long(e.time as jlong),
            JValue::Object(&data),
        ];
        env.call_method(listener, jni_str!("hear"), jni_sig!("(IJJJ[B)V"), &args)?;
        Ok(())
    });
    if heard.is_err() {
        env.exception_describe();
        env.exception_clear();
    }
}

#[jni_mangle("io.github.unayung.omaportal.Core")]
pub fn new_key<'l>(mut env: EnvUnowned<'l>, _: JObject<'l>) -> JString<'l> {
    env.with_env(|env| match ssh::new_key() {
        Ok(key) => env.new_string(key),
        Err(e) => failed(env, e),
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}
#[jni_mangle("io.github.unayung.omaportal.Core")]
pub fn public_key<'l>(mut env: EnvUnowned<'l>, _: JObject<'l>, key: JString<'l>) -> JString<'l> {
    env.with_env(|env| match ssh::public_half(&key.try_to_string(env)?) {
        Ok(half) => env.new_string(half),
        Err(e) => failed(env, e),
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}
#[jni_mangle("io.github.unayung.omaportal.Core")]
pub fn forget<'l>(_: EnvUnowned<'l>, _: JObject<'l>) {
    ssh::forget();
}

#[jni_mangle("io.github.unayung.omaportal.Core")]
pub fn ask<'l>(
    mut env: EnvUnowned<'l>,
    _: JObject<'l>,
    to: JString<'l>,
    request: JString<'l>,
) -> JByteArray<'l> {
    env.with_env(|env| {
        let (to, request) = (machine(env, &to)?, request.try_to_string(env)?);
        match ssh::ask(&to, &request) {
            Ok(answer) => env.byte_array_from_slice(&answer),
            Err(e) => failed(env, e),
        }
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}

#[jni_mangle("io.github.unayung.omaportal.Core")]
pub fn open<'l>(
    mut env: EnvUnowned<'l>,
    _: JObject<'l>,
    to: JString<'l>,
    request: JString<'l>,
    listener: JObject<'l>,
) -> jlong {
    env.with_env(|env| -> Result<jlong> {
        let (to, request) = (machine(env, &to)?, request.try_to_string(env)?);
        let listener: Global<JObject> = env.new_global_ref(listener)?;
        let session = Arc::new(Session::default());
        let (own, vm) = (session.clone(), JavaVM::singleton()?);
        std::thread::spawn(move || {
            vm.attach_current_thread(|env| -> Result<()> {
                own.run(&to, &request, |event| hear(env, &listener, event));
                Ok(())
            })
        });
        Ok(Arc::into_raw(session) as jlong)
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}
#[jni_mangle("io.github.unayung.omaportal.Core")]
pub fn ack<'l>(_: EnvUnowned<'l>, _: JObject<'l>, to: jlong, id: jlong, decode_us: jlong) {
    session(to).ack(id as u64, decode_us as u64);
}
#[jni_mangle("io.github.unayung.omaportal.Core")]
pub fn send<'l>(
    mut env: EnvUnowned<'l>,
    _: JObject<'l>,
    to: jlong,
    geometry: jlong,
    command: JString<'l>,
) -> jboolean {
    env.with_env(|env| -> Result<jboolean> {
        let command = command.try_to_string(env)?;
        Ok(session(to).input(geometry as u64, &command).is_ok())
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}
#[jni_mangle("io.github.unayung.omaportal.Core")]
pub fn paste<'l>(
    mut env: EnvUnowned<'l>,
    _: JObject<'l>,
    to: jlong,
    geometry: jlong,
    data: JByteArray<'l>,
) -> jboolean {
    env.with_env(|env| -> Result<jboolean> {
        let data = env.convert_byte_array(&data)?;
        Ok(session(to).paste(geometry as u64, &data).is_ok())
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}
#[jni_mangle("io.github.unayung.omaportal.Core")]
pub fn give<'l>(
    mut env: EnvUnowned<'l>,
    _: JObject<'l>,
    to: jlong,
    change: jint,
    data: JByteArray<'l>,
) {
    env.with_env(|env| -> Result<()> {
        session(to).give(change as u32, &env.convert_byte_array(&data)?);
        Ok(())
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}
#[jni_mangle("io.github.unayung.omaportal.Core")]
pub fn close<'l>(_: EnvUnowned<'l>, _: JObject<'l>, session: jlong) {
    unsafe { Arc::from_raw(session as *const Session) }.close();
}
