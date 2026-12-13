// A Flutter web app served by Dart on Demand as a static site: the node
// serves the files from `flutter build web` and never starts a process.
//
// It uses path URLs (`/hello/dart`, not `/#/hello/dart`). A browser that
// opens one of those, or reloads it, asks the server for that path, which
// has no file: the node answers with index.html (a single-page app, which
// Flutter apps are by default), and the router below shows the page.

import 'package:flutter_web_plugins/url_strategy.dart';
import 'package:material_ui/material_ui.dart';

void main() {
  usePathUrlStrategy();
  runApp(const App());
}

class App extends StatelessWidget {
  const App({super.key});

  @override
  Widget build(BuildContext context) {
    return MaterialApp(
      title: 'Flutter on Dart on Demand',
      debugShowCheckedModeBanner: false,
      theme: ThemeData(colorSchemeSeed: Colors.indigo),
      darkTheme: ThemeData(colorSchemeSeed: Colors.indigo, brightness: Brightness.dark),
      onGenerateRoute: (settings) => MaterialPageRoute(settings: settings, builder: (_) => page(settings.name ?? '/')),
    );
  }
}

/// The page for a path: `/`, `/about`, `/hello/<name>`, or not found.
Widget page(String path) {
  final parts = Uri.parse(path).pathSegments.where((s) => s.isNotEmpty).toList();
  return switch (parts) {
    [] => const HomePage(),
    ['about'] => const AboutPage(),
    ['hello', final name] => HelloPage(name: name),
    _ => NotFoundPage(path: path),
  };
}

/// A page with a title, a body and links to other pages.
class Frame extends StatelessWidget {
  const Frame({super.key, required this.title, required this.children});

  final String title;
  final List<Widget> children;

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: AppBar(
        title: Text(title),
        actions: [
          TextButton(onPressed: () => go(context, '/'), child: const Text('Home')),
          TextButton(onPressed: () => go(context, '/about'), child: const Text('About')),
          const SizedBox(width: 8),
        ],
      ),
      body: Center(
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 640),
          child: ListView(padding: const EdgeInsets.all(24), children: children),
        ),
      ),
    );
  }
}

/// Opens `path`, replacing this page, so the address bar shows it.
void go(BuildContext context, String path) => Navigator.of(context).pushReplacementNamed(path);

class HomePage extends StatefulWidget {
  const HomePage({super.key});

  @override
  State<HomePage> createState() => _HomePageState();
}

class _HomePageState extends State<HomePage> {
  int _count = 0;
  final _name = TextEditingController(text: 'dart');

  @override
  void dispose() {
    _name.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final text = Theme.of(context).textTheme;
    return Frame(
      title: 'Flutter on Dart on Demand',
      children: [
        Text('A Flutter web app, served as a static site', style: text.headlineSmall),
        const SizedBox(height: 8),
        const Text(
          'Deployed with one command, dod deploy. The node serves the files from flutter build web '
          'itself: there is no server process, so this app uses no memory while nobody looks at it.',
        ),
        const SizedBox(height: 24),
        Card(
          child: Padding(
            padding: const EdgeInsets.all(16),
            child: Row(
              children: [
                Expanded(child: Text('Clicked $_count times', style: text.titleMedium)),
                FilledButton.icon(
                  onPressed: () => setState(() => _count++),
                  icon: const Icon(Icons.add),
                  label: const Text('Click'),
                ),
              ],
            ),
          ),
        ),
        const SizedBox(height: 16),
        Card(
          child: Padding(
            padding: const EdgeInsets.all(16),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text('Deep links', style: text.titleMedium),
                const SizedBox(height: 8),
                const Text('Open a page by its address, then reload it: it still works.'),
                const SizedBox(height: 12),
                Row(
                  children: [
                    Expanded(
                      child: TextField(
                        controller: _name,
                        decoration: const InputDecoration(labelText: 'Your name', prefixText: '/hello/'),
                        onSubmitted: (_) => _hello(),
                      ),
                    ),
                    const SizedBox(width: 12),
                    FilledButton.tonal(onPressed: _hello, child: const Text('Open')),
                  ],
                ),
              ],
            ),
          ),
        ),
      ],
    );
  }

  void _hello() {
    final name = _name.text.trim();
    if (name.isNotEmpty) go(context, '/hello/${Uri.encodeComponent(name)}');
  }
}

class HelloPage extends StatelessWidget {
  const HelloPage({super.key, required this.name});

  final String name;

  @override
  Widget build(BuildContext context) {
    final text = Theme.of(context).textTheme;
    return Frame(
      title: 'Hello',
      children: [
        Text('Hello, ${Uri.decodeComponent(name)}!', style: text.displaySmall),
        const SizedBox(height: 16),
        const Text(
          'This page came from the address. Reload it: the server has no file at this path, '
          'so it answers with index.html, and Flutter shows this page again.',
        ),
      ],
    );
  }
}

class AboutPage extends StatelessWidget {
  const AboutPage({super.key});

  @override
  Widget build(BuildContext context) {
    final text = Theme.of(context).textTheme;
    return Frame(
      title: 'About',
      children: [
        Text('How it works', style: text.headlineSmall),
        const SizedBox(height: 16),
        const Text('1. dod deploy finds a Flutter project (sdk: flutter in pubspec.yaml).'),
        const Text('2. It runs flutter build web --release and uploads build/web.'),
        const Text('3. Every node serves those files itself, without starting anything.'),
        const Text('4. A page the browser asks for that has no file gets index.html, so deep links work.'),
        const SizedBox(height: 16),
        const Text('Source: github.com/ishafiul/dart_on_demand, in examples/flutter_web.'),
      ],
    );
  }
}

class NotFoundPage extends StatelessWidget {
  const NotFoundPage({super.key, required this.path});

  final String path;

  @override
  Widget build(BuildContext context) {
    return Frame(
      title: 'Not found',
      children: [
        Text('No page at $path', style: Theme.of(context).textTheme.headlineSmall),
        const SizedBox(height: 16),
        FilledButton(onPressed: () => go(context, '/'), child: const Text('Go home')),
      ],
    );
  }
}
