import 'dart:async';

import 'package:flutter/foundation.dart' show setEquals;
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../l10n/localizations.dart';
import 'clip_text.dart';
import 'companion_controller.dart';
import 'formatters.dart';
import 'inbox_widgets.dart';
import 'reading_text.dart';
import 'tokens.dart';
import 'widgets.dart';

enum _Filter { all, favorite, text, link, code, file }

class ClipboardPanel extends StatefulWidget {
  const ClipboardPanel({
    super.key,
    required this.scroll,
    required this.controller,
    required this.computer,
    required this.query,
    required this.resetQuery,
  });
  final CompanionController controller;
  final ScrollController scroll;
  final ComputerView computer;
  final String query;
  final VoidCallback resetQuery;

  @override
  State<ClipboardPanel> createState() => _ClipboardPanelState();
}

class _ClipboardPanelState extends State<ClipboardPanel>
    with AutomaticKeepAliveClientMixin {
  ScrollController get _scroll => widget.scroll;
  _Filter _filter = _Filter.all;
  String get _query => widget.query;
  Timer? _lookup;
  int _searchRevision = 0;
  bool _searching = false;
  bool _searchFailed = false;
  Map<String, String> _excerpts = const {};

  @override
  void initState() {
    super.initState();
    _refreshSearch();
  }

  void _refreshSearch() {
    _lookup?.cancel();
    final revision = ++_searchRevision;
    _excerpts = const {};
    _searchFailed = false;
    final room = widget.computer.room;
    final query = _query;
    _searching =
        query.isNotEmpty && widget.computer.longTextVersions.isNotEmpty;
    if (!_searching) return;
    _lookup = Timer(const Duration(milliseconds: 140), () async {
      final result = await widget.controller.findLongClips(room, query);
      if (!mounted || revision != _searchRevision) return;
      setState(() {
        _searching = false;
        _searchFailed = result == null;
        _excerpts = result ?? const {};
      });
    });
  }

  @override
  void didUpdateWidget(ClipboardPanel oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.query != widget.query ||
        oldWidget.computer.room != widget.computer.room ||
        (_query.isNotEmpty &&
            !setEquals(
              oldWidget.computer.longTextVersions,
              widget.computer.longTextVersions,
            ))) {
      _refreshSearch();
    }
    if (oldWidget.query != widget.query) {
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted && _scroll.hasClients) _scroll.jumpTo(0);
      });
    }
  }

  @override
  bool get wantKeepAlive => true;

  @override
  void dispose() {
    _lookup?.cancel();
    super.dispose();
  }

  bool _matches(Map<String, Object?> item) {
    if (item['sensitive'] == true) {
      return _filter == _Filter.all && _query.isEmpty;
    }
    final kind = item['kind'];
    final file = item['fileName'] != null || kind == 'file' || kind == 'image';
    final bool match = switch (_filter) {
      _Filter.all => true,
      _Filter.favorite => item['favorite'] == true,
      _Filter.link => kind == 'url',
      _Filter.file => file,
      _Filter.code => kind == 'code' || kind == 'command' || kind == 'json',
      _Filter.text => !file && (kind == 'text' || kind == 'path'),
    };
    if (!match || _query.isEmpty) return match;
    if (_excerpts.containsKey(item['version'])) return true;
    return [
      'title',
      'preview',
      'fileName',
      'source',
    ].any((key) => (item[key] as String? ?? '').toLowerCase().contains(_query));
  }

  void _update(_Filter filter) {
    setState(() => _filter = filter);
    if (_scroll.hasClients) _scroll.jumpTo(0);
  }

  @override
  Widget build(BuildContext context) {
    super.build(context);
    final t = DingTokens.of(context);
    final computer = widget.computer;
    final items = computer.items;
    final results = items.where(_matches).toList();
    final pending = computer.pendingFiles;
    final favorites = items
        .where((item) => item['sensitive'] != true && item['favorite'] == true)
        .length;
    final filtered = _query.isNotEmpty || _filter != _Filter.all;
    final controller = widget.controller;
    return CustomScrollView(
      controller: _scroll,
      keyboardDismissBehavior: ScrollViewKeyboardDismissBehavior.onDrag,
      slivers: [
        SliverPadding(
          padding: const EdgeInsets.symmetric(horizontal: 16),
          sliver: SliverToBoxAdapter(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                FilterStrip<_Filter>(
                  selected: _filter,
                  options: {
                    _Filter.all: context.words.all,
                    _Filter.favorite: favorites > 0
                        ? '${context.words.starred} $favorites'
                        : context.words.starred,
                    _Filter.text: context.words.text,
                    _Filter.link: context.words.links,
                    _Filter.code: context.words.code,
                    _Filter.file: context.words.files,
                  },
                  onChange: _update,
                ),
                if (results.isNotEmpty && _query.isNotEmpty)
                  Padding(
                    padding: const EdgeInsets.fromLTRB(3, 3, 3, 9),
                    child: Text(
                      _searching
                          ? context.words.searchingText
                          : context.words.matches(results.length),
                      style: TextStyle(fontSize: 12, color: t.textSecondary),
                    ),
                  )
                else
                  const SizedBox(height: 5),
              ],
            ),
          ),
        ),
        if (_searchFailed)
          SliverToBoxAdapter(
            child: TextButton.icon(
              icon: const Icon(Icons.refresh_rounded),
              label: Text(context.words.searchUnavailable),
              onPressed: () => setState(_refreshSearch),
            ),
          ),
        if (results.isEmpty && _searching)
          SliverToBoxAdapter(
            child: LinearProgressIndicator(
              semanticsLabel: context.words.searchingText,
              backgroundColor: t.accentSoft,
            ),
          )
        else if (results.isEmpty)
          SliverFillRemaining(
            hasScrollBody: false,
            child: InboxEmpty(
              mascot: _query.isNotEmpty
                  ? 'assets/dingdong-icon.png'
                  : 'assets/dingdong-rest-icon.png',
              title: !filtered
                  ? context.words.emptyClips
                  : _filter == _Filter.favorite && _query.isEmpty
                  ? context.words.emptyStars
                  : context.words.noMatches,
              body: !filtered
                  ? context.words.clipHint
                  : _filter == _Filter.favorite && _query.isEmpty
                  ? context.words.starHint
                  : context.words.searchHint,
              onReset: filtered
                  ? () {
                      widget.resetQuery();
                      _update(_Filter.all);
                    }
                  : null,
            ),
          )
        else
          SliverPadding(
            padding: const EdgeInsets.fromLTRB(16, 0, 16, 8),
            sliver: SliverList.builder(
              itemCount: results.length,
              itemBuilder: (context, index) {
                final item = results[index];
                final id = item['id']! as String;
                return _ClipboardCard(
                  key: ValueKey(id),
                  item: item,
                  excerpt: _excerpts[item['version']],
                  query: _query,
                  first: _query.isNotEmpty && index == 0,
                  last: index == results.length - 1,
                  start: index == 0 || (_query.isNotEmpty && index == 1),
                  controller: controller,
                  computer: computer,
                  pending: pending.contains(id),
                  onFavorite: () {
                    HapticFeedback.selectionClick();
                    controller.setFavorite(
                      computer.room,
                      id,
                      item['favorite'] != true,
                    );
                  },
                  onCopy: () => controller.copyItem(
                    computer.room,
                    id,
                    item['version'] as String?,
                  ),
                  onDownload: () => controller.send({
                    'cmd': 'requestFile',
                    'room': computer.room,
                    'itemId': id,
                    'version': item['fileVersion'],
                  }),
                );
              },
            ),
          ),
        if (results.isNotEmpty && _query.isEmpty)
          SliverToBoxAdapter(
            child: Padding(
              padding: const EdgeInsets.fromLTRB(18, 4, 18, 10),
              child: Text(
                [
                  context.words.items(results.length),
                  if (computer.lastSyncAt case final sync?)
                    context.words.lastSync(
                      compactTime(sync, words: context.words),
                    ),
                ].join('  ·  '),
                textAlign: TextAlign.center,
                style: TextStyle(color: t.textSecondary, fontSize: 12),
              ),
            ),
          ),
      ],
    );
  }
}

class _ClipboardCard extends StatelessWidget {
  const _ClipboardCard({
    super.key,
    required this.item,
    required this.excerpt,
    required this.query,
    required this.first,
    required this.start,
    required this.last,
    required this.controller,
    required this.computer,
    required this.pending,
    required this.onCopy,
    required this.onDownload,
    required this.onFavorite,
  });
  final Map<String, Object?> item;
  final String? excerpt;
  final String query;
  final bool first;
  final bool start;
  final bool last;
  final CompanionController controller;
  final ComputerView computer;
  final bool pending;
  final VoidCallback onCopy;
  final VoidCallback onDownload;
  final VoidCallback onFavorite;

  @override
  Widget build(BuildContext context) {
    final t = DingTokens.of(context);
    final kind = item['kind'] as String? ?? 'text';
    final sensitive = item['sensitive'] == true;
    final file = sensitive ? null : item['fileName'] as String?;
    final size = file == null ? '' : formatBytes(item['fileSize'] as int?);
    final favorite = item['favorite'] == true;
    final source = sensitive ? null : item['source'] as String?;
    final updated = parseDate(item['updatedAt']);
    final stamp = compactTime(updated, words: context.words);
    final origin = [
      computer.label,
      if (source != null && source.isNotEmpty && source != computer.label)
        source,
      if (updated != null) formatTime(updated, words: context.words),
    ].join('  ·  ');
    final raw = sensitive ? '' : (item['title'] as String? ?? '').trim();
    final title = sensitive
        ? context.words.sensitive
        : raw.isEmpty
        ? file ?? kindLabel(kind, words: context.words)
        : raw;
    final preview = sensitive
        ? context.words.privateHint
        : file ??
              excerpt ??
              item['preview'] as String? ??
              context.words.unavailable;
    final code = kind == 'code' || kind == 'json' || kind == 'command';
    final downloadable = item['downloadable'] != false;
    final VoidCallback? action = sensitive
        ? null
        : file == null
        ? (item['hasContent'] == true ? onCopy : null)
        : downloadable && computer.connected && !pending
        ? onDownload
        : null;
    final label = file == null
        ? context.words.copy
        : !downloadable
        ? context.words.tooLarge
        : pending
        ? context.words.fetching
        : computer.connected
        ? context.words.download
        : context.words.offline;
    final actionIcon = file == null
        ? Icons.copy_rounded
        : Icons.file_download_outlined;
    final glyph = _ClipGlyph(kind: kind, sensitive: sensitive, file: file);
    void details() {
      final navigator = Navigator.of(context);
      showInboxSheet(
        context,
        controller: controller,
        room: computer.room,
        available: (current) => current.items.any(
          (entry) =>
              entry['id'] == item['id'] &&
              entry['sensitive'] != true &&
              entry['version'] == item['version'] &&
              entry['fileVersion'] == item['fileVersion'] &&
              (item['version'] == null || current.connected) &&
              entry['title'] == item['title'] &&
              entry['preview'] == item['preview'] &&
              entry['fileName'] == item['fileName'] &&
              entry['source'] == item['source'],
        ),
        title: title,
        summary: origin,
        children: [
          const SizedBox(height: 5),
          Row(
            children: [
              glyph,
              const SizedBox(width: 12),
              Expanded(
                child: Text(
                  [
                    kindLabel(kind, words: context.words),
                    if (size.isNotEmpty) size,
                  ].join('  ·  '),
                  style: TextStyle(
                    fontSize: 14,
                    fontWeight: FontWeight.w600,
                    color: t.textSecondary,
                  ),
                ),
              ),
              ListenableBuilder(
                listenable: controller,
                builder: (context, _) {
                  final entry = controller.computers
                      .where((c) => c.room == computer.room)
                      .firstOrNull
                      ?.items
                      .where((clip) => clip['id'] == item['id'])
                      .firstOrNull;
                  return _Star(
                    favorite: entry?['favorite'] == true,
                    onTap: entry == null || entry['sensitive'] == true
                        ? null
                        : () => controller.setFavorite(
                            computer.room,
                            entry['id']! as String,
                            entry['favorite'] != true,
                          ),
                  );
                },
              ),
            ],
          ),
          const SizedBox(height: 14),
          if (item['version'] case final String version
              when item['truncated'] == true)
            ClipText(
              controller: controller,
              room: computer.room,
              version: version,
              openFull: excerpt != null && query.isNotEmpty,
              preview: preview,
              code: code,
              query: query,
            )
          else
            ReadingText(
              preview,
              query: query,
              style: TextStyle(
                fontSize: 16,
                height: 1.65,
                color: t.text,
                fontFamily: code ? 'monospace' : null,
              ),
            ),
          if (item['truncated'] == true && item['version'] == null)
            Padding(
              padding: const EdgeInsets.only(top: 15),
              child: Text(
                context.words.previewHint,
                style: TextStyle(
                  color: t.textSecondary,
                  fontSize: 13,
                  height: 1.5,
                ),
              ),
            ),
          const SizedBox(height: 18),
        ],
        footer: DingButton(
          icon: actionIcon,
          expand: true,
          label: file == null ? context.words.copyAll : label,
          onPressed: action == null
              ? null
              : () {
                  navigator.pop();
                  action();
                },
        ),
      );
    }

    final body = preview.trim();
    final showTitle =
        raw.isNotEmpty &&
        !_repeatsPreview(
          raw,
          body,
          kindLabel(kind, words: context.words),
          query,
        );
    final primary = showTitle || body.isEmpty ? title : body;
    final mono = code && !showTitle;
    final large = MediaQuery.textScalerOf(context).scale(15) > 20;
    final text = Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        MatchText(
          primary,
          query: query,
          maxLines: large ? 3 : 2,
          excerpt: true,
          style: TextStyle(
            fontSize: mono || (kind == 'url' && !showTitle) ? 14 : 15,
            height: 1.4,
            fontWeight: showTitle || file != null
                ? FontWeight.w500
                : FontWeight.w400,
            color: t.text,
            fontFamily: mono ? 'monospace' : null,
          ),
        ),
        if (showTitle && body.isNotEmpty && body != primary)
          Padding(
            padding: const EdgeInsets.only(top: 3),
            child: MatchText(
              body,
              query: query,
              excerpt: true,
              maxLines: query.isEmpty ? 1 : 2,
              style: TextStyle(
                fontSize: code ? 13 : 14,
                height: 1.45,
                fontFamily: code ? 'monospace' : null,
                color: t.textSecondary,
              ),
            ),
          ),
      ],
    );
    final sourceHit =
        query.isNotEmpty && source?.toLowerCase().contains(query) == true;
    final metadata = [
      if (file != null && action == null) label,
      if (sourceHit)
        source!
      else if (size.isNotEmpty)
        size
      else if (source != null && source.isNotEmpty && source != computer.label)
        source,
    ].join('  ·  ');
    final hasMeta = metadata.isNotEmpty || stamp.isNotEmpty;
    final meta = Row(
      children: [
        glyph,
        const SizedBox(width: 6),
        Expanded(
          child: _ClipMeta(source: metadata, stamp: stamp, query: query),
        ),
      ],
    );
    final actions = [
      _Star(favorite: favorite, onTap: onFavorite),
      DingAction(
        label: label,
        icon: actionIcon,
        color: t.accent,
        onPressed: action,
        size: 19,
      ),
    ];
    const radius = Radius.circular(16);
    return Padding(
      padding: EdgeInsets.only(bottom: first ? 6 : 0),
      child: Material(
        color: t.surface,
        shape: RoundedRectangleBorder(
          borderRadius: BorderRadius.vertical(
            top: start ? radius : Radius.zero,
            bottom: last || first ? radius : Radius.zero,
          ),
          side: first
              ? BorderSide(color: t.accent, width: 1.5)
              : BorderSide.none,
        ),
        clipBehavior: Clip.antiAlias,
        child: InkWell(
          onTap: sensitive ? null : details,
          child: Container(
            margin: const EdgeInsets.only(left: 15),
            padding: const EdgeInsets.fromLTRB(0, 11, 6, 11),
            decoration: !first && !last
                ? BoxDecoration(
                    border: Border(
                      bottom: BorderSide(color: t.border, width: .6),
                    ),
                  )
                : null,
            child: sensitive
                ? Row(
                    children: [
                      glyph,
                      const SizedBox(width: 9),
                      Expanded(
                        child: Text(
                          title,
                          style: TextStyle(
                            fontSize: 14,
                            color: t.textSecondary,
                          ),
                        ),
                      ),
                    ],
                  )
                : Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      Row(
                        children: [
                          Expanded(
                            child: large
                                ? meta
                                : Column(
                                    crossAxisAlignment:
                                        CrossAxisAlignment.stretch,
                                    children: [
                                      text,
                                      if (hasMeta) ...[
                                        const SizedBox(height: 5),
                                        meta,
                                      ],
                                    ],
                                  ),
                          ),
                          ...actions,
                        ],
                      ),
                      if (large) text,
                    ],
                  ),
          ),
        ),
      ),
    );
  }
}

// The desktop uses the first non-empty line (possibly ellipsized) as a
// title. Preserve a distinct title, including a search hit only it contains.
bool _repeatsPreview(String title, String body, String kind, String query) {
  if (body.isEmpty) return false;
  if (query.isNotEmpty &&
      title.toLowerCase().contains(query) &&
      !body.toLowerCase().contains(query)) {
    return false;
  }
  if (title == kind || title == body) return true;
  final newline = body.indexOf('\n');
  if (newline >= 0 && title == body.substring(0, newline).trimRight()) {
    return true;
  }
  return title.length > 1 &&
      title.endsWith('…') &&
      body.startsWith(title.substring(0, title.length - 1));
}

/// Keep the clock intact. Let the actual rendered widths decide when to
/// break the line, including during rotation or a change of text scale.
class _ClipMeta extends StatelessWidget {
  const _ClipMeta({
    required this.source,
    required this.stamp,
    required this.query,
  });

  final String source;
  final String stamp;
  final String query;

  @override
  Widget build(BuildContext context) {
    final style = TextStyle(
      fontSize: 12,
      height: 1.4,
      color: DingTokens.of(context).textSecondary,
    );
    return Wrap(
      spacing: 9,
      children: [
        if (source.isNotEmpty)
          MatchText(
            source,
            query: query,
            maxLines: 1,
            excerpt: true,
            style: style,
          ),
        if (stamp.isNotEmpty) Text(stamp, style: style),
      ],
    );
  }
}

class _Star extends StatelessWidget {
  const _Star({required this.favorite, required this.onTap});
  final bool favorite;
  final VoidCallback? onTap;
  @override
  Widget build(BuildContext context) {
    final t = DingTokens.of(context);
    return Semantics(
      toggled: favorite,
      child: IconButton(
        tooltip: favorite ? context.words.unstar : context.words.star,
        onPressed: onTap,
        color: favorite ? t.star : t.textSecondary,
        icon: AnimatedSwitcher(
          duration: dingMotion(context, 185),
          switchInCurve: Curves.easeOutBack,
          transitionBuilder: (child, animation) =>
              ScaleTransition(scale: animation, child: child),
          child: Icon(
            favorite ? Icons.star_rounded : Icons.star_border_rounded,
            key: ValueKey(favorite),
            size: 21,
          ),
        ),
      ),
    );
  }
}

/// A quiet icon beside the source identifies the type without a second label.
class _ClipGlyph extends StatelessWidget {
  const _ClipGlyph({
    required this.kind,
    required this.sensitive,
    required this.file,
  });
  final String kind;
  final bool sensitive;
  final String? file;

  @override
  Widget build(BuildContext context) {
    final t = DingTokens.of(context);
    final icon = switch (sensitive ? 'private' : kind) {
      'private' => Icons.lock_outline_rounded,
      'url' => Icons.link_rounded,
      'command' => Icons.terminal_rounded,
      'code' || 'json' => Icons.code_rounded,
      'path' => Icons.folder_open_rounded,
      'image' => Icons.image_outlined,
      'file' => Icons.description_outlined,
      _ => Icons.notes_rounded,
    };
    final ext = file?.split('.').lastOrNull ?? '';
    final longName =
        file != null &&
        file!.length > 24 &&
        file!.contains('.') &&
        RegExp(r'^[a-zA-Z0-9]{1,4}$').hasMatch(ext);
    return Semantics(
      label: sensitive
          ? context.words.privateHint
          : kindLabel(kind, words: context.words),
      child: ExcludeSemantics(
        child: longName
            ? Text(
                ext.toUpperCase(),
                textScaler: MediaQuery.textScalerOf(
                  context,
                ).clamp(maxScaleFactor: 1.25),
                style: TextStyle(
                  fontSize: 11,
                  color: t.textSecondary,
                  fontWeight: FontWeight.w500,
                ),
              )
            : Icon(icon, color: t.textSecondary, size: sensitive ? 18 : 16),
      ),
    );
  }
}
