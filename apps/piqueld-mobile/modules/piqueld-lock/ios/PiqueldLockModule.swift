import ExpoModulesCore
import LocalAuthentication
import SwiftUI

public final class PiqueldLockModule: Module {
    public func definition() -> ModuleDefinition {
        Name("PiqueldLock")

        AsyncFunction("whenUnlocked") { () async in
            await AppLock.shared.whenUnlocked()
        }
        AsyncFunction("timeout") { () async -> Int? in
            await AppLock.shared.policy?.seconds
        }
        AsyncFunction("configure") { (seconds: Int?) async throws -> Bool in
            try await AppLock.shared.configure(seconds)
        }
    }
}

public final class PiqueldLockSubscriber: ExpoAppDelegateSubscriber {
    public func applicationWillResignActive(_ application: UIApplication) {
        AppLock.shared.deactivate()
    }

    public func applicationDidEnterBackground(_ application: UIApplication) {
        AppLock.shared.background()
    }

    public func applicationDidBecomeActive(_ application: UIApplication) {
        AppLock.shared.activate()
    }
}

@MainActor
private final class AppLock: ObservableObject {
    static let shared = AppLock()

    private var coverWindow: UIWindow?
    private var backgrounded: ContinuousClock.Instant?
    @Published private var active = false
    private var locked = true
    private var waiting: [CheckedContinuation<Void, Never>] = []
    private(set) var policy: LockPolicy?
    @Published private var prompt: DeviceAuthentication?
    @Published private var problem: String?
    @Published private var biometric = false

    func whenUnlocked() async {
        if active && !locked { return }
        await withCheckedContinuation { waiting.append($0) }
    }

    func deactivate() {
        active = false
        cover()
    }

    private func cover() {
        guard let window = UIApplication.shared.delegate?.window ?? nil,
              let scene = window.windowScene else { return }
        if coverWindow?.windowScene !== scene {
            let cover = UIWindow(windowScene: scene)
            cover.windowLevel = .alert + 1
            cover.backgroundColor = .systemGroupedBackground
            cover.rootViewController = UIHostingController(rootView: LockScreen(lock: self))
            coverWindow = cover
        }
        window.alpha = 0
        window.accessibilityElementsHidden = true
        coverWindow?.makeKeyAndVisible()
    }

    func background() {
        #if targetEnvironment(simulator) && PIQUELD_UI_TESTS
        if ProcessInfo.processInfo.environment["PIQUELD_TEST_ENROLLMENT"] != nil {
            let window = UIApplication.shared.delegate?.window ?? nil
            precondition(window?.alpha == 0 && window?.accessibilityElementsHidden == true)
            precondition(coverWindow?.isHidden == false)
        }
        #endif
        backgrounded = .now
        prompt?.cancel()
        prompt = nil
    }

    func activate() {
        active = true
        if locked && policy == nil {
            do {
                policy = try LockStore.read()
                locked = policy != nil
                problem = nil
            } catch {
                problem = "Can’t read app lock. Unlock this device and try again."
            }
        }
        let current = policy == nil ? nil : DeviceAuthentication().enrollment
        if let policy, let backgrounded,
           policy.requiresUnlock(after: backgrounded.duration(to: .now), enrollment: current) {
            locked = true
        }
        backgrounded = nil
        if locked {
            biometric = policy?.allowsBiometrics(current) == true
            cover()
        } else {
            reveal()
        }
    }

    private func reveal() {
        locked = false
        guard active else { return }
        if let coverWindow {
            coverWindow.isHidden = true
            if let window = UIApplication.shared.delegate?.window ?? nil {
                window.alpha = 1
                window.accessibilityElementsHidden = false
                window.makeKey()
            }
        }
        for continuation in waiting { continuation.resume() }
        waiting.removeAll()
    }

    func configure(_ seconds: Int?) async throws -> Bool {
        guard active, !locked, prompt == nil else { return false }
        let next: LockPolicy?
        if let seconds {
            if let policy {
                next = LockPolicy(seconds: seconds, enrollment: policy.enrollment)
            } else {
                guard try await authenticate(.setup) else { return false }
                next = LockPolicy(seconds: seconds, enrollment: DeviceAuthentication().enrollment)
            }
        } else {
            next = nil
        }
        try LockStore.save(next)
        policy = next
        return true
    }

    private func authenticate(_ method: DeviceAuthentication.Method) async throws -> Bool {
        let attempt = DeviceAuthentication()
        if method == .biometrics && policy?.allowsBiometrics(attempt.enrollment) != true {
            biometric = false
            return false
        }
        prompt = attempt
        defer { if prompt === attempt { prompt = nil } }
        do {
            let success = try await attempt.authenticate(method)
            return success && prompt === attempt
        } catch let error as LAError where [.userCancel, .systemCancel, .appCancel].contains(error.code) {
            return false
        }
    }

    private func unlock(_ method: DeviceAuthentication.Method) async {
        guard active, locked, prompt == nil, let policy else { return }
        problem = nil
        do {
            guard try await authenticate(method) else { return }
            let current = DeviceAuthentication().enrollment
            if method == .biometrics && !policy.allowsBiometrics(current) {
                biometric = false
                return
            }
            if policy.enrollment != current {
                let next = LockPolicy(seconds: policy.seconds, enrollment: current)
                try LockStore.save(next)
                self.policy = next
            }
            reveal()
        } catch {
            problem = "Couldn’t unlock. Try again or check your device passcode in Settings."
        }
    }

    private struct LockScreen: SwiftUI.View {
        @ObservedObject var lock: AppLock
        @Environment(\.colorScheme) var appearance

        var body: some View {
            let accent = appearance == .dark
                ? Color(red: 0.765, green: 0.69, blue: 0.96)
                : Color(red: 0.416, green: 0.278, blue: 0.722)
            VStack(spacing: 20) {
                Image(systemName: "lock.fill").font(.largeTitle).foregroundStyle(accent)
                    .accessibilityHidden(true)
                Text("piqueld is locked").font(.title2.bold())
                if let problem = lock.problem {
                    Text(problem).foregroundStyle(.secondary)
                }
                if lock.policy == nil {
                    Button("Try again") { lock.activate() }
                } else {
                    if lock.biometric {
                        Button("Unlock") { Task { await lock.unlock(.biometrics) } }
                            .buttonStyle(.borderedProminent)
                            .foregroundStyle(appearance == .dark ? .black : .white)
                    } else {
                        Text("Biometrics changed or aren’t available. Use your device passcode.")
                            .foregroundStyle(.secondary)
                    }
                    Button("Use passcode") { Task { await lock.unlock(.passcode) } }
                }
            }
            .opacity(lock.active ? 1 : 0)
            .disabled(lock.prompt != nil)
            .multilineTextAlignment(.center)
            .controlSize(.large)
            .tint(accent)
            .padding()
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .background(Color(uiColor: .systemGroupedBackground))
        }
    }
}
