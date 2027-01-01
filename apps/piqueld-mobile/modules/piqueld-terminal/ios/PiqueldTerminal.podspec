Pod::Spec.new do |s|
  s.name = 'PiqueldTerminal'
  s.version = '1.0.0'
  s.summary = 'Interactive piqueld service terminal'
  s.author = 'Source Origin'
  s.homepage = 'https://github.com/sourceorigin-dev/piqueld'
  s.license = 'Apache-2.0'
  s.source = { git: s.homepage + '.git' }
  s.platform = :ios, '16.4'
  s.swift_version = '5.9'
  s.static_framework = true
  s.dependency 'ExpoModulesCore'
  s.source_files = '**/*.swift'
  s.pod_target_xcconfig = { 'DEFINES_MODULE' => 'YES' }
  s.dependency 'SwiftTerm', '1.21.0'
end
