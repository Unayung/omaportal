import GameController
import SwiftUI

/// The computers, and what the chosen one has open.
struct Launcher: View {
    @Environment(Store.self) private var store
    @State private var chosen: Machine.ID?
    @State private var editing: Machine?
    @State private var target: Target?

    #if DEBUG
    private static var pad: GCVirtualController?
    #endif
    /// See bin/build.
    private static let version: String = {
        let said = { Bundle.main.object(forInfoDictionaryKey: $0) as? String ?? "" }
        return "Version \(said("CFBundleShortVersionString")) · build \(said("CFBundleVersion")) (\(said("OmaportalCommit")))"
    }()

    var body: some View {
        NavigationSplitView {
            List(selection: $chosen) {
                ForEach(store.machines) { machine in
                    Label(machine.name, systemImage: "desktopcomputer").tag(machine.id)
                        .contextMenu {
                            Button("Edit", systemImage: "pencil") { editing = machine }
                            Button("Remove", systemImage: "trash", role: .destructive) { store.machines.removeAll { $0.id == machine.id } }
                        }
                }
            }
            .safeAreaInset(edge: .bottom) {
                Text(Self.version).font(.caption).foregroundStyle(.secondary).textSelection(.enabled).padding(8)
            }
            .navigationTitle("Omaportal")
            .toolbar { Button("Add a computer", systemImage: "plus") { editing = Machine() } }
            .overlay {
                if store.machines.isEmpty {
                    ContentUnavailableView {
                        Label("No computers yet", systemImage: "desktopcomputer")
                    } description: {
                        Text("Add a Mac, or a computer with Linux or Windows, that has Omaportal.")
                    } actions: {
                        Button("Add a computer") { editing = Machine() }.buttonStyle(.borderedProminent)
                    }
                }
            }
        } detail: {
            if let machine = store.machines.first(where: { $0.id == chosen }) {
                Contents(machine: machine) { target = $0 }.id(machine)
            } else {
                Text("Choose a computer").foregroundStyle(.secondary)
            }
        }
        .sheet(item: $editing) { Editor(machine: $0) { chosen = $0 } }
        .fullScreenCover(item: $target) { Portal(target: $0) }
        .onAppear {
            chosen = chosen ?? store.machines.first?.id
            #if DEBUG
            if let request = ProcessInfo.processInfo.environment["OMAPORTAL_TEST_OPEN"], !request.isEmpty, let machine = store.machines.first {
                target = Target(machine: machine, request: request, title: request)
            }
            if ProcessInfo.processInfo.environment["OMAPORTAL_TEST_PAD"] != nil {
                let configuration = GCVirtualController.Configuration()
                configuration.elements = [GCInputButtonA]
                Self.pad = GCVirtualController(configuration: configuration)
                // Only then does it take the values that it is given.
                Self.pad?.updateConfiguration(forElement: GCInputButtonA) { $0.isHidden = true; return $0 }
                Self.pad?.connect()
                Timer.scheduledTimer(withTimeInterval: 3, repeats: true) { _ in
                    Self.pad?.setValue(1, forButtonElement: GCInputButtonA)
                    DispatchQueue.main.asyncAfter(deadline: .now() + 0.2) { Self.pad?.setValue(0, forButtonElement: GCInputButtonA) }
                }
            }
            #endif
        }
    }
}

private struct Contents: View {
    let machine: Machine
    let open: (Target) -> Void
    @Environment(Store.self) private var store
    @State private var catalog: Catalog?
    @State private var problem: Problem?
    @State private var filter = ""
    /// The row that has asked whether to quit its app, and what became of the last one.
    @State private var quitting: String?
    @State private var asked = Date.distantPast
    @State private var note: String?

    var body: some View {
        List {
            if let problem { trouble(problem) }
            if let note { Text(note).foregroundStyle(Style.warning) }
            if let catalog {
                let windows = catalog.windows.filter { matches($0.title) || matches(catalog.apps[$0.bundle]?.name ?? "") }
                if !windows.isEmpty {
                    Section("Open") {
                        ForEach(windows) { window in
                            row(window.title, catalog.apps[window.bundle]?.name, catalog.apps[window.bundle]?.icon, quits: window.bundle, id: "window \(window.id)") {
                                open(Target(machine: machine, request: "window \(window.id) \(window.pid) \(Self.rate)", title: window.title))
                            }
                        }
                    }
                }
                Section {
                    // Windows has no other screen than its own.
                    if !catalog.has("windows") {
                        row("Desktop in the size of this \(Style.device)", "One more screen", nil) {
                            open(Target(machine: machine, request: "virtual \(Self.size) \(Self.rate) cursor2 audio", title: "Desktop"))
                        }
                    }
                    row("Desktop as it is there", nil, nil) {
                        open(Target(machine: machine, request: "main \(Self.size) \(Self.rate) cursor2 audio", title: "Desktop", follows: false))
                    }
                }
                let apps = catalog.apps.filter { matches($0.value.name) }.sorted { $0.value.name.localizedStandardCompare($1.value.name) == .orderedAscending }
                Section("Apps") {
                    ForEach(apps, id: \.key) { id, app in
                        row(app.name, nil, app.icon, quits: id, id: "app \(id)") {
                            open(Target(machine: machine, request: "mirror \(id) \(Self.rate)", title: app.name))
                        }
                    }
                }
            } else if problem == nil {
                HStack { ProgressView(); Text("Connecting…").foregroundStyle(.secondary) }
            }
        }
        .searchable(text: $filter, prompt: "Open…")
        .navigationTitle(machine.name)
        .refreshable { await load() }
        .task(id: store.returns) {
            // Windows come and go.
            while !Task.isCancelled {
                await load()
                try? await Task.sleep(for: .seconds(problem == nil ? 5 : 15))
            }
        }
    }
    /// To begin with. The view asks for its own as soon as it is there.
    private static var size: String {
        let screen = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first
        let size = screen.flatMap { PortalView.pixels($0.coordinateSpace.bounds.size, scale: $0.screen.scale) }
        return size.map { "\($0.width) \($0.height)" } ?? "2360 1640"
    }
    /// Megabits per second.
    private static let rate = 30

    private func matches(_ text: String) -> Bool { filter.isEmpty || text.localizedCaseInsensitiveContains(filter) }

    private func load() async {
        do {
            let data = try await Core.ask(store.json(machine), "catalog")
            catalog = try JSONDecoder().decode(Catalog.self, from: data)
            problem = nil
        } catch {
            if Task.isCancelled { return }
            problem = error as? Problem ?? Problem(text: "It answers in a way that this app doesn't understand. Update Omaportal there.")
        }
    }

    private func row(_ title: String, _ detail: String?, _ icon: String?, quits app: String? = nil, id: String = "", action: @escaping () -> Void) -> some View {
        HStack(spacing: 12) {
            Button {
                (quitting, note) = (nil, nil)
                action()
            } label: {
                HStack(spacing: 12) {
                    Icon(data: icon).frame(width: 28, height: 28)
                    Text(title).lineLimit(1).foregroundStyle(.primary)
                    if let detail { Text(detail).font(.caption).foregroundStyle(.secondary).lineLimit(1) }
                    Spacer()
                }
                .contentShape(.rect)
            }
            .hoverEffect()
            if let app, catalog?.canQuit(app) == true {
                Button { quit(app, id) } label: {
                    Group {
                        if quitting == id {
                            Text("Quit?").font(.callout.weight(.medium)).foregroundStyle(Style.warning)
                        } else {
                            Image(systemName: "xmark").font(.footnote).foregroundStyle(.secondary)
                        }
                    }
                    .frame(minWidth: 44, minHeight: 32)
                    .contentShape(.rect)
                }
                .accessibilityLabel(quitting == id ? "Really quit" : "Quit")
                .hoverEffect()
            }
        }
        .buttonStyle(.plain)
    }

    /// The first time only asks, because a game or a terminal may end without a question.
    private func quit(_ app: String, _ id: String) {
        let name = catalog?.apps[app]?.name ?? app
        guard quitting == id else {
            (quitting, asked) = (id, .now)
            let count = catalog?.windows.count { $0.bundle == app } ?? 0
            note = count > 1 ? "This closes all \(count) windows of \(name)." : nil
            return
        }
        // Nobody has asked twice with a double tap.
        guard asked.timeIntervalSinceNow < -0.5 else { return }
        quitting = nil
        note = "Asking \(name) to quit…"
        Task {
            do {
                _ = try await Core.ask(store.json(machine), "quit \(app)")
                // It needs a moment, or asks somebody about unsaved work.
                try? await Task.sleep(for: .seconds(0.8))
                await load()
                note = catalog?.canQuit(app) == true ? "\(name) is still open. It may be asking about unsaved work." : nil
            } catch {
                note = error.localizedDescription
            }
        }
    }

    @ViewBuilder private func trouble(_ problem: Problem) -> some View {
        Section {
            if let print = problem.unknown ?? problem.changed {
                // On Windows the file is closed to everybody but administrators.
                let command = machine.windows ? "ssh-keyscan -t ed25519 localhost | ssh-keygen -lf -" : "ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub"
                Text(problem.changed == nil ? "Is this your computer?" : "This isn't the computer it was before").font(.headline)
                Text(problem.changed == nil
                    ? "It says that its key has this fingerprint. On that computer, \(command) shows it, too."
                    : "Its key has changed. That happens after its system was installed again, but it could also be another computer in between.")
                    .foregroundStyle(.secondary)
                Text(print).font(.callout.monospaced()).textSelection(.enabled)
                Button("Connect to it") { trust(print) }.foregroundStyle(problem.changed == nil ? Style.accent : Style.warning)
            } else if problem.refused {
                Text("It doesn't let this \(Style.device) in yet").font(.headline)
                KeyCard()
            } else {
                Text(problem.text).foregroundStyle(Style.warning)
            }
        }
    }
    private func trust(_ print: String) {
        guard let index = store.machines.firstIndex(where: { $0.id == machine.id }) else { return }
        store.machines[index].known = print
    }
}

private struct Icon: View {
    let data: String?
    var body: some View {
        if let data, let bytes = Data(base64Encoded: data), let image = UIImage(data: bytes) {
            Image(uiImage: image).resizable().scaledToFit()
        } else {
            Image(systemName: "macwindow").foregroundStyle(Style.accent)
        }
    }
}

/// How to let this iPad in.
private struct KeyCard: View {
    @Environment(Store.self) private var store
    var body: some View {
        let line = store.publicKey
        VStack(alignment: .leading, spacing: 10) {
            Text("Add this line to ~/.ssh/authorized_keys on that computer:").foregroundStyle(.secondary)
            Text(line).font(.caption.monospaced()).textSelection(.enabled)
            HStack {
                Button("Copy", systemImage: "doc.on.doc") { UIPasteboard.general.string = line }
                ShareLink(item: line)
            }
            .buttonStyle(.bordered)
        }
    }
}

private struct Editor: View {
    @State var machine: Machine
    let saved: (Machine.ID) -> Void
    @Environment(Store.self) private var store
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            Form {
                TextField("Name", text: $machine.name)
                TextField("Address, such as mini.local", text: $machine.host).keyboardType(.URL)
                TextField("User name there", text: $machine.user)
                TextField("Port", value: $machine.port, format: .number.grouping(.never)).keyboardType(.numberPad)
                Toggle("It runs Windows", isOn: $machine.windows)
                Section("Key of this \(Style.device)") { KeyCard() }
            }
            .textInputAutocapitalization(.never)
            .autocorrectionDisabled()
            .navigationTitle("Computer")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Save", action: save).disabled(machine.host.isEmpty || machine.user.isEmpty)
                }
            }
        }
    }
    private func save() {
        if machine.name.isEmpty { machine.name = machine.host }
        if let index = store.machines.firstIndex(where: { $0.id == machine.id }) {
            if store.machines[index].host != machine.host { machine.known = nil }
            store.machines[index] = machine
        } else {
            store.machines.append(machine)
        }
        saved(machine.id)
        dismiss()
    }
}
