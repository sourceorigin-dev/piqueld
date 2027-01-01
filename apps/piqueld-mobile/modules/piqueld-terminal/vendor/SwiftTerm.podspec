Pod::Spec.new do |s|
  s.name = 'SwiftTerm'
  s.version = '1.21.0'
  s.summary = 'Native terminal emulation for iOS'
  s.author = 'Miguel de Icaza'
  s.homepage = 'https://github.com/migueldeicaza/SwiftTerm'
  s.license = { type: 'MIT', file: 'LICENSE' }
  s.source = {
    http: 'https://codeload.github.com/migueldeicaza/SwiftTerm/tar.gz/222bb3b8dfeeb64ebc37873f5564e5fd241fcbb5',
    type: :tgz,
    sha256: '0dd16eb1b913148be29f652c4ed64f0a858edfe00f202a75d0a39a495f77fac6'
  }
  s.platform = :ios, '16.4'
  s.swift_version = '5.9'
  s.source_files = 'Sources/SwiftTerm/**/*.swift'
  s.resource_bundles = { "SwiftTermLicense" => ["LICENSE"] }
  s.pod_target_xcconfig = { 'DEFINES_MODULE' => 'YES' }
  s.prepare_command = <<~SH
    cat > Sources/SwiftTerm/BuildInfo.swift <<'SWIFT'
    enum SwiftTermBuildInfo {
        static let tag = "v#{s.version}"
        static let version = tag
        static let branch: String? = nil
    }
    SWIFT
  SH
end
