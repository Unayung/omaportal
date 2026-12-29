package io.github.unayung.omaportal

import android.Manifest
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.BitmapFactory
import android.net.Uri
import android.os.Build
import android.provider.Settings
import android.util.Base64
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TextField
import androidx.compose.material3.TextFieldDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import java.text.Collator
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import org.json.JSONException

/** The computers, and what the chosen one has open. */
@Composable
fun Launcher(store: Store, open: (Target) -> Unit) {
    var chosen by rememberSaveable { mutableStateOf(store.machines.firstOrNull()?.id) }
    var editing by remember { mutableStateOf<Machine?>(null) }
    val machine = store.machines.firstOrNull { it.id == chosen }
    BoxWithConstraints(Modifier.fillMaxSize().windowInsetsPadding(WindowInsets.safeDrawing)) {
        val wide = maxWidth >= 600.dp
        val contents = @Composable { machine: Machine ->
            Contents(store, machine, if (wide) null else ({ chosen = null }), { editing = machine }, open)
        }
        if (wide) {
            Row {
                Box(Modifier.width(280.dp)) { Computers(store.machines, chosen, { chosen = it }) { editing = Machine() } }
                Box(Modifier.weight(1f)) {
                    if (machine != null) contents(machine) else Text("Choose a computer", Modifier.align(Alignment.Center), Style.faint)
                }
            }
        } else if (machine != null) {
            BackHandler { chosen = null }
            contents(machine)
        } else {
            Computers(store.machines, null, { chosen = it }) { editing = Machine() }
        }
    }
    editing?.let { old ->
        Editor(store, old) { new ->
            editing = null
            if (new != null) chosen = new.id
        }
    }
}

@Composable
private fun Computers(machines: List<Machine>, chosen: String?, choose: (String) -> Unit, add: () -> Unit) {
    Column(Modifier.fillMaxSize()) {
        Head("Omaportal") { IconButton(add) { Icon(Icons.add, "Add a computer") } }
        if (machines.isEmpty()) {
            Column(Modifier.weight(1f).fillMaxWidth().padding(32.dp), Arrangement.spacedBy(14.dp, Alignment.CenterVertically), Alignment.CenterHorizontally) {
                Icon(Icons.computer, null, Modifier.size(48.dp), Style.accent)
                Text("No computers yet", fontSize = 18.sp, fontWeight = FontWeight.Medium)
                Text("Add a Mac, or a computer with Linux or Windows, that has Omaportal.", color = Style.faint, textAlign = TextAlign.Center)
                Button(add) { Text("Add a computer") }
            }
        } else {
            LazyColumn(Modifier.weight(1f), contentPadding = PaddingValues(horizontal = 12.dp)) {
                items(machines, { it.id }) { machine ->
                    Row(
                        Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(if (machine.id == chosen) Style.card else Color.Transparent)
                            .clickable { choose(machine.id) }.heightIn(min = 56.dp).padding(horizontal = 14.dp),
                        Arrangement.spacedBy(14.dp), Alignment.CenterVertically,
                    ) {
                        Icon(Icons.computer, null, tint = Style.accent)
                        Text(machine.name, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    }
                }
            }
        }
        val version = "Version ${BuildConfig.VERSION_NAME} · build ${BuildConfig.VERSION_CODE} (${BuildConfig.COMMIT})"
        Text(version, Modifier.padding(20.dp), Style.faint, fontSize = 12.sp)
    }
}

@Composable
private fun Head(title: String, back: (() -> Unit)? = null, buttons: @Composable () -> Unit) {
    Row(Modifier.fillMaxWidth().heightIn(min = 64.dp).padding(start = if (back == null) 24.dp else 4.dp, end = 8.dp), verticalAlignment = Alignment.CenterVertically) {
        if (back != null) IconButton(back) { Icon(Icons.back, "Back") }
        Text(title, Modifier.weight(1f), fontSize = 22.sp, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis)
        buttons()
    }
}

/** What a computer has open, and what it could open. */
@Composable
private fun Contents(store: Store, machine: Machine, back: (() -> Unit)?, edit: () -> Unit, open: (Target) -> Unit) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val life = LocalLifecycleOwner.current.lifecycle
    val catalog = store.catalogs[machine.id]
    var problem by remember(machine) { mutableStateOf<Problem?>(null) }
    var filter by rememberSaveable(machine.id) { mutableStateOf("") }
    var tries by remember { mutableIntStateOf(0) }
    // The row that has asked whether to quit its app, and what became of the last one.
    var quitting by remember(machine) { mutableStateOf<String?>(null) }
    var asked by remember { mutableLongStateOf(0) }
    var note by remember(machine) { mutableStateOf<String?>(null) }
    val near = rememberNear()

    suspend fun load() {
        problem = try {
            store.catalogs[machine.id] = Catalog(ask(store.json(machine), "catalog"))
            null
        } catch (e: Problem) {
            e
        } catch (_: JSONException) {
            Problem("It answers in a way that this app doesn't understand. Update Omaportal there.")
        }
        if (problem != null) store.catalogs.remove(machine.id)
    }
    LaunchedEffect(machine, tries, near.allowed) {
        near.ask()
        // Windows come and go.
        life.repeatOnLifecycle(Lifecycle.State.STARTED) {
            while (true) {
                load()
                delay(if (problem == null) 5000 else 15000)
            }
        }
    }

    // The first time only asks, because a game or a terminal may end without a question.
    fun quit(app: String, row: String) {
        val name = catalog?.apps[app]?.name ?: app
        if (quitting != row) {
            quitting = row
            asked = System.currentTimeMillis()
            val count = catalog?.windows.orEmpty().count { it.app == app }
            note = if (count > 1) "This closes all $count windows of $name." else null
            return
        }
        // Nobody has asked twice with a double tap.
        if (System.currentTimeMillis() - asked < 500) return
        quitting = null
        note = "Asking $name to quit…"
        scope.launch {
            note = try {
                ask(store.json(machine), "quit $app")
                // It needs a moment, or asks somebody about unsaved work.
                delay(800)
                load()
                if (store.catalogs[machine.id]?.canQuit(app) == true) "$name is still open. It may be asking about unsaved work." else null
            } catch (e: Problem) {
                e.text
            }
        }
    }

    Column(Modifier.fillMaxSize()) {
        Head(machine.name, back) { More(edit) { store.remove(machine) } }
        TextField(
            filter, { filter = it }, Modifier.fillMaxWidth().padding(horizontal = 16.dp),
            placeholder = { Text("Open…") }, leadingIcon = { Icon(Icons.find, null) }, singleLine = true, shape = CircleShape,
            trailingIcon = if (filter.isEmpty()) null else ({ IconButton({ filter = "" }) { Icon(Icons.close, "Clear") } }),
            colors = TextFieldDefaults.colors(focusedIndicatorColor = Color.Transparent, unfocusedIndicatorColor = Color.Transparent),
            keyboardOptions = plain(),
        )
        LazyColumn(Modifier.weight(1f), contentPadding = PaddingValues(16.dp)) {
            problem?.let { item("problem") { Trouble(store, machine, it, near, { print -> store.put(machine.copy(known = print)) }) { tries++ } } }
            note?.let { item("note") { Text(it, Modifier.padding(vertical = 10.dp), Style.warning) } }
            if (catalog != null) {
                val row = Row(catalog, quitting, ::quit) { request, title, follows ->
                    quitting = null
                    note = null
                    open(Target(machine, request, title, follows))
                }
                fun matches(text: String?) = text.orEmpty().contains(filter, ignoreCase = true)
                val windows = catalog.windows.filter { matches(it.title) || matches(catalog.apps[it.app]?.name) }
                if (windows.isNotEmpty()) {
                    section("Open")
                    items(windows, { "window ${it.id}" }) {
                        val app = catalog.apps[it.app]
                        row.Show("window ${it.id}", it.title, app?.name, app?.icon, it.app, "window ${it.id} ${it.pid} $RATE")
                    }
                }
                section(null)
                val size = context.resources.displayMetrics.run { Picture.pixels(widthPixels, heightPixels, density) }.let { "${it?.width ?: 2360} ${it?.height ?: 1640}" }
                // Windows has no other screen than its own.
                if (!catalog.has("windows")) {
                    item("virtual") { row.Show("virtual", "Desktop in the size of this ${Style.device}", "One more screen", null, null, "virtual $size $RATE cursor2 audio", "Desktop") }
                }
                item("main") { row.Show("main", "Desktop as it is there", null, null, null, "main $size $RATE cursor2 audio", "Desktop", follows = false) }
                val apps = catalog.apps.filter { matches(it.value.name) }.toList().sortedWith(compareBy(Collator.getInstance()) { it.second.name })
                section("Apps")
                items(apps, { "app ${it.first}" }) { (id, app) -> row.Show("app $id", app.name, null, app.icon, id, "mirror $id $RATE") }
            } else if (problem == null) {
                item("wait") {
                    Row(Modifier.padding(vertical = 16.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
                        CircularProgressIndicator(Modifier.size(20.dp), strokeWidth = 2.dp)
                        Text("Connecting…", color = Style.faint)
                    }
                }
            }
        }
    }
}

/** Megabits per second. */
private const val RATE = 30

private fun LazyListScope.section(name: String?) = item("section $name") {
    if (name == null) Spacer(Modifier.size(12.dp)) else Text(name, Modifier.padding(top = 18.dp, bottom = 6.dp), Style.faint, fontSize = 13.sp, fontWeight = FontWeight.Medium)
}

/** Shows something to open, with a button that quits its app if the computer can do that. */
private class Row(
    private val catalog: Catalog, private val quitting: String?, private val quit: (app: String, row: String) -> Unit,
    private val open: (request: String, title: String, follows: Boolean) -> Unit,
) {
    @Composable
    fun Show(row: String, title: String, detail: String?, icon: String?, app: String?, request: String, name: String = title, follows: Boolean = true) {
        Row(Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).clickable { open(request, name, follows) }.heightIn(min = 56.dp).padding(start = 6.dp), verticalAlignment = Alignment.CenterVertically) {
            Symbol(icon)
            Column(Modifier.weight(1f).padding(horizontal = 14.dp, vertical = 6.dp)) {
                Text(title, maxLines = 1, overflow = TextOverflow.Ellipsis)
                if (detail != null) Text(detail, color = Style.faint, fontSize = 12.sp, lineHeight = 16.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
            if (app == null || !catalog.canQuit(app)) return@Row
            val really = quitting == row
            Box(Modifier.clip(CircleShape).clickable { quit(app, row) }.size(if (really) 72.dp else 48.dp, 48.dp).semantics { contentDescription = if (really) "Really quit" else "Quit" }, Alignment.Center) {
                if (really) Text("Quit?", color = Style.warning, fontWeight = FontWeight.Medium) else Icon(Icons.close, null, Modifier.size(20.dp), Style.faint)
            }
        }
    }

    @Composable
    private fun Symbol(icon: String?) {
        val picture = remember(icon) { icon?.let { Base64.decode(it, Base64.DEFAULT) }?.let { BitmapFactory.decodeByteArray(it, 0, it.size) }?.asImageBitmap() }
        if (picture != null) Image(picture, null, Modifier.size(32.dp)) else Icon(Icons.window, null, Modifier.size(32.dp).padding(3.dp), Style.accent)
    }
}

@Composable
private fun More(edit: () -> Unit, remove: () -> Unit) {
    var open by remember { mutableStateOf(false) }
    Box {
        IconButton({ open = true }) { Icon(Icons.more, "More") }
        DropdownMenu(open, { open = false }) {
            for ((name, does) in listOf("Edit" to edit, "Remove" to remove)) {
                DropdownMenuItem({ Text(name) }, {
                    open = false
                    does()
                })
            }
        }
    }
}

/** Android's permission to reach what is in the same network, which came with version 17. */
private class Near(val allowed: Boolean, val ask: () -> Unit)

private const val NEARBY = Manifest.permission.ACCESS_LOCAL_NETWORK

@Composable
private fun rememberNear(): Near {
    val context = LocalContext.current
    fun look() = Build.VERSION.SDK_INT < Build.VERSION_CODES.CINNAMON_BUN || context.checkSelfPermission(NEARBY) == PackageManager.PERMISSION_GRANTED
    var allowed by remember { mutableStateOf(look()) }
    var asked by rememberSaveable { mutableStateOf(false) }
    val question = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { allowed = it }
    // It can also be given in the settings.
    val life = LocalLifecycleOwner.current.lifecycle
    LaunchedEffect(life) { life.repeatOnLifecycle(Lifecycle.State.RESUMED) { allowed = look() } }
    return Near(allowed) {
        if (!allowed && !asked) {
            asked = true
            question.launch(NEARBY)
        }
    }
}

@Composable
private fun Trouble(store: Store, machine: Machine, problem: Problem, near: Near, trust: (String) -> Unit, retry: () -> Unit) {
    val context = LocalContext.current
    Column(Modifier.fillMaxWidth().background(Style.card, RoundedCornerShape(16.dp)).padding(20.dp), Arrangement.spacedBy(12.dp)) {
        val print = problem.unknown ?: problem.changed
        if (print != null) {
            val new = problem.changed == null
            // On Windows the file is closed to everybody but administrators.
            val command = if (machine.windows) "ssh-keyscan -t ed25519 localhost | ssh-keygen -lf -" else "ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub"
            Title(if (new) "Is this your computer?" else "This isn't the computer it was before")
            Text(
                if (new) "It says that its key has this fingerprint. On that computer, $command shows it, too."
                else "Its key has changed. That happens after its system was installed again, but it could also be another computer in between.",
                color = Style.faint,
            )
            SelectionContainer { Text(print, fontFamily = FontFamily.Monospace, fontSize = 14.sp) }
            OutlinedButton({ trust(print) }) { Text("Connect to it", color = if (new) Style.accent else Style.warning) }
        } else if (problem.refused) {
            Title("It doesn't let this ${Style.device} in yet")
            KeyCard(store)
            OutlinedButton(retry) { Text("Try again") }
        } else {
            Text(problem.text, color = Style.warning)
            if (!near.allowed) {
                Text("Android keeps this app away from other devices in your network. Allow Nearby devices for it in the settings.", color = Style.faint)
            }
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                OutlinedButton(retry) { Text("Try again") }
                if (!near.allowed) {
                    OutlinedButton({
                        context.startActivity(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", context.packageName, null)))
                    }) { Text("Settings") }
                }
            }
        }
    }
}

@Composable
private fun Title(text: String) = Text(text, fontSize = 17.sp, fontWeight = FontWeight.Medium)

/** How to let this device in. */
@Composable
private fun ColumnScope.KeyCard(store: Store) {
    val context = LocalContext.current
    val line = store.publicKey
    Text("Add this line to ~/.ssh/authorized_keys on that computer:", color = Style.faint)
    SelectionContainer { Text(line, fontFamily = FontFamily.Monospace, fontSize = 13.sp) }
    Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        Labeled(Icons.copy, "Copy") { context.getSystemService(ClipboardManager::class.java).setPrimaryClip(ClipData.newPlainText("", line)) }
        Labeled(Icons.share, "Share") {
            context.startActivity(Intent.createChooser(Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, line), null))
        }
    }
}

@Composable
private fun Labeled(icon: ImageVector, name: String, does: () -> Unit) {
    OutlinedButton(does) {
        Icon(icon, null, Modifier.padding(end = 8.dp).size(18.dp))
        Text(name)
    }
}

/** For names and addresses, which nobody wants corrected. */
private fun plain(type: KeyboardType = KeyboardType.Text) = KeyboardOptions(KeyboardCapitalization.None, autoCorrectEnabled = false, keyboardType = type)

/** Ends with the computer as it is now, or with nothing. */
@Composable
private fun Editor(store: Store, old: Machine, done: (Machine?) -> Unit) {
    var machine by remember { mutableStateOf(old) }
    var port by remember { mutableStateOf(old.port.toString()) }
    fun save() {
        val same = machine.host == old.host
        val new = machine.copy(name = machine.name.ifEmpty { machine.host }, port = port.toIntOrNull() ?: 22, known = if (same) old.known else null)
        store.put(new)
        done(new)
    }
    Dialog({ done(null) }, DialogProperties(usePlatformDefaultWidth = false, dismissOnClickOutside = false)) {
        Column(
            Modifier.padding(16.dp).widthIn(max = 560.dp).imePadding().background(Style.background, RoundedCornerShape(24.dp)).padding(20.dp).verticalScroll(rememberScrollState()),
            Arrangement.spacedBy(12.dp),
        ) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                TextButton({ done(null) }) { Text("Cancel") }
                Text("Computer", Modifier.weight(1f), textAlign = TextAlign.Center, fontSize = 17.sp, fontWeight = FontWeight.Medium)
                TextButton(::save, enabled = machine.host.isNotBlank() && machine.user.isNotBlank()) { Text("Save") }
            }
            @Composable
            fun Field(name: String, value: String, type: KeyboardType = KeyboardType.Text, change: (String) -> Unit) =
                OutlinedTextField(value, { change(it.trimStart()) }, Modifier.fillMaxWidth(), label = { Text(name) }, singleLine = true, keyboardOptions = plain(type))
            Field("Name", machine.name) { machine = machine.copy(name = it) }
            Field("Address, such as mini.local", machine.host, KeyboardType.Uri) { machine = machine.copy(host = it.trim()) }
            Field("User name there", machine.user) { machine = machine.copy(user = it.trim()) }
            Field("Port", port, KeyboardType.Number) { port = it }
            Row(
                Modifier.fillMaxWidth().toggleable(machine.windows, role = Role.Switch) { machine = machine.copy(windows = it) }.padding(vertical = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text("It runs Windows", Modifier.weight(1f))
                Switch(machine.windows, null)
            }
            Text("Key of this ${Style.device}", Modifier.padding(top = 8.dp), Style.faint, fontSize = 13.sp, fontWeight = FontWeight.Medium)
            KeyCard(store)
        }
    }
}
