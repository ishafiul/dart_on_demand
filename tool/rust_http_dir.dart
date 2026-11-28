// Prints the directory of the rust_http package resolved for the given package dir.
import 'dart:convert';
import 'dart:io';

void main(List<String> args) {
  final dir = Directory(args.isEmpty ? '.' : args.first).absolute;
  final config = File('${dir.path}/.dart_tool/package_config.json');
  final json = jsonDecode(config.readAsStringSync()) as Map<String, dynamic>;
  for (final p in json['packages'] as List) {
    if (p['name'] == 'rust_http') {
      stdout.write(Directory.fromUri(config.uri.resolve(p['rootUri'] as String)).path);
      return;
    }
  }
  stderr.writeln('rust_http not found in ${config.path}; run dart pub get');
  exit(1);
}
