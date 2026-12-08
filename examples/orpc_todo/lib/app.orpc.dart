// GENERATED CODE - DO NOT MODIFY BY HAND
// dart format width=80

// **************************************************************************
// RpcModuleGenerator
// **************************************************************************

// ignore_for_file: unnecessary_import

export 'package:orpc_todo/app.dart';
export 'package:orpc_todo/todo/todo_module.orpc.dart';

import 'package:dart_orpc/dart_orpc.dart';
import 'package:orpc_todo/app.dart';
import 'package:orpc_todo/todo/todo_controller.dart';
import 'package:orpc_todo/todo/todo_module.orpc.dart';
import 'package:orpc_todo/todo/todo_service.dart';

class _$AppModuleContainer {
  _$AppModuleContainer({
    required this.todoService,
    required this.todoController,
  });

  final TodoService todoService;

  final TodoController todoController;

  Future<void> dispose() => disposeRpcProviders([todoController, todoService]);
}

_$AppModuleContainer _$createAppModuleContainer() {
  final todoService = TodoService();
  final todoController = TodoController(todoService);

  return _$AppModuleContainer(
    todoService: todoService,
    todoController: todoController,
  );
}

RpcProcedureRegistry _$createAppModuleProcedureRegistryFromContainer(
  _$AppModuleContainer container,
) {
  final metadataRegistry = _$appModuleProcedureMetadata;
  return RpcProcedureRegistry([
    RpcUnaryProcedure<Null, TodoListDto>(
      method: 'todo.list',
      decodeInput: (rawInput) =>
          expectNoRpcInput(rawInput, context: 'RPC method "todo.list"'),
      encodeOutput: (output) => encodeRpcOutputJsonWithLuthor<TodoListDto>(
        output: output,
        method: 'todo.list',
        toJson: (output) => output.toJson(),
        validateJson: $TodoListDtoSchema.validate,
      ),
      metadata: metadataRegistry['todo.list']!,

      handler: (context, input) => container.todoController.list(context),
    ),
    RpcUnaryProcedure<CreateTodoDto, TodoDto>(
      method: 'todo.create',
      decodeInput: (rawInput) => decodeRpcInputWithLuthor<CreateTodoDto>(
        rawInput: rawInput,
        method: 'todo.create',
        validate: $CreateTodoDtoValidate,
      ),
      encodeOutput: (output) => encodeRpcOutputJsonWithLuthor<TodoDto>(
        output: output,
        method: 'todo.create',
        toJson: (output) => output.toJson(),
        validateJson: $TodoDtoSchema.validate,
      ),
      metadata: metadataRegistry['todo.create']!,

      handler: (context, input) =>
          container.todoController.create(context, input),
    ),
    RpcUnaryProcedure<TodoIdDto, TodoDto>(
      method: 'todo.get',
      decodeInput: (rawInput) => decodeRpcInputWithLuthor<TodoIdDto>(
        rawInput: rawInput,
        method: 'todo.get',
        validate: $TodoIdDtoValidate,
      ),
      encodeOutput: (output) => encodeRpcOutputJsonWithLuthor<TodoDto>(
        output: output,
        method: 'todo.get',
        toJson: (output) => output.toJson(),
        validateJson: $TodoDtoSchema.validate,
      ),
      metadata: metadataRegistry['todo.get']!,

      handler: (context, input) => container.todoController.get(context, input),
    ),
    RpcUnaryProcedure<UpdateTodoDto, TodoDto>(
      method: 'todo.update',
      decodeInput: (rawInput) => decodeRpcInputWithLuthor<UpdateTodoDto>(
        rawInput: rawInput,
        method: 'todo.update',
        validate: $UpdateTodoDtoValidate,
      ),
      encodeOutput: (output) => encodeRpcOutputJsonWithLuthor<TodoDto>(
        output: output,
        method: 'todo.update',
        toJson: (output) => output.toJson(),
        validateJson: $TodoDtoSchema.validate,
      ),
      metadata: metadataRegistry['todo.update']!,

      handler: (context, input) =>
          container.todoController.update(context, input),
    ),
    RpcUnaryProcedure<TodoIdDto, TodoDto>(
      method: 'todo.delete',
      decodeInput: (rawInput) => decodeRpcInputWithLuthor<TodoIdDto>(
        rawInput: rawInput,
        method: 'todo.delete',
        validate: $TodoIdDtoValidate,
      ),
      encodeOutput: (output) => encodeRpcOutputJsonWithLuthor<TodoDto>(
        output: output,
        method: 'todo.delete',
        toJson: (output) => output.toJson(),
        validateJson: $TodoDtoSchema.validate,
      ),
      metadata: metadataRegistry['todo.delete']!,

      handler: (context, input) =>
          container.todoController.delete(context, input),
    ),
  ]);
}

RpcProcedureRegistry _$createAppModuleProcedureRegistry() =>
    _$createAppModuleProcedureRegistryFromContainer(
      _$createAppModuleContainer(),
    );

RpcProcedureRegistry dartOrpcCreateAppModuleProcedureRegistry() =>
    _$createAppModuleProcedureRegistry();

({RpcProcedureRegistry procedures, RestRouteRegistry restRoutes})
_$createAppModuleRuntime() {
  final container = _$createAppModuleContainer();
  return (
    procedures: _$createAppModuleProcedureRegistryFromContainer(container),
    restRoutes: _$createAppModuleRestRouteRegistryFromContainer(container),
  );
}

({RpcProcedureRegistry procedures, RestRouteRegistry restRoutes})
dartOrpcCreateAppModuleRuntime() => _$createAppModuleRuntime();

RestRouteRegistry _$createAppModuleRestRouteRegistryFromContainer(
  _$AppModuleContainer container,
) {
  final metadataRegistry = _$appModuleProcedureMetadata;
  return RestRouteRegistry([
    RestUnaryRoute(
      method: 'GET',
      path: '/todos',
      handler: (context, request, pathParameters) async {
        final output = await container.todoController.list(context);
        return encodeRpcOutputJsonWithLuthor<TodoListDto>(
          output: output,
          method: 'todo.list',
          toJson: (output) => output.toJson(),
          validateJson: $TodoListDtoSchema.validate,
        );
      },
      metadata: metadataRegistry['todo.list']!,
    ),
    RestUnaryRoute(
      method: 'POST',
      path: '/todos',
      handler: (context, request, pathParameters) async {
        final rawInput = decodeRestRpcInputBody(
          request,
          route: 'POST /todos',
          parameterName: 'input',
        );
        final input = ((rawInput) => decodeRpcInputWithLuthor<CreateTodoDto>(
          rawInput: rawInput,
          method: 'todo.create',
          validate: $CreateTodoDtoValidate,
        ))(rawInput);
        final output = await container.todoController.create(context, input);
        return encodeRpcOutputJsonWithLuthor<TodoDto>(
          output: output,
          method: 'todo.create',
          toJson: (output) => output.toJson(),
          validateJson: $TodoDtoSchema.validate,
        );
      },
      metadata: metadataRegistry['todo.create']!,
    ),
    RestUnaryRoute(
      method: 'GET',
      path: '/todos/:id',
      handler: (context, request, pathParameters) async {
        final rawInput = <String, Object?>{};
        rawInput['id'] = decodeRestScalarParameter<String>(
          rawValue: pathParameters['id'],
          source: 'path parameter',
          name: 'id',
          route: 'GET /todos/:id',
        );
        final input = ((rawInput) => decodeRpcInputWithLuthor<TodoIdDto>(
          rawInput: rawInput,
          method: 'todo.get',
          validate: $TodoIdDtoValidate,
        ))(rawInput);
        final output = await container.todoController.get(context, input);
        return encodeRpcOutputJsonWithLuthor<TodoDto>(
          output: output,
          method: 'todo.get',
          toJson: (output) => output.toJson(),
          validateJson: $TodoDtoSchema.validate,
        );
      },
      metadata: metadataRegistry['todo.get']!,
    ),
    RestUnaryRoute(
      method: 'PATCH',
      path: '/todos/:id',
      handler: (context, request, pathParameters) async {
        final rawInput = decodeRestRpcInputBody(
          request,
          route: 'PATCH /todos/:id',
          parameterName: 'input',
        );
        rawInput['id'] = decodeRestScalarParameter<String>(
          rawValue: pathParameters['id'],
          source: 'path parameter',
          name: 'id',
          route: 'PATCH /todos/:id',
        );
        final input = ((rawInput) => decodeRpcInputWithLuthor<UpdateTodoDto>(
          rawInput: rawInput,
          method: 'todo.update',
          validate: $UpdateTodoDtoValidate,
        ))(rawInput);
        final output = await container.todoController.update(context, input);
        return encodeRpcOutputJsonWithLuthor<TodoDto>(
          output: output,
          method: 'todo.update',
          toJson: (output) => output.toJson(),
          validateJson: $TodoDtoSchema.validate,
        );
      },
      metadata: metadataRegistry['todo.update']!,
    ),
    RestUnaryRoute(
      method: 'DELETE',
      path: '/todos/:id',
      handler: (context, request, pathParameters) async {
        final rawInput = <String, Object?>{};
        rawInput['id'] = decodeRestScalarParameter<String>(
          rawValue: pathParameters['id'],
          source: 'path parameter',
          name: 'id',
          route: 'DELETE /todos/:id',
        );
        final input = ((rawInput) => decodeRpcInputWithLuthor<TodoIdDto>(
          rawInput: rawInput,
          method: 'todo.delete',
          validate: $TodoIdDtoValidate,
        ))(rawInput);
        final output = await container.todoController.delete(context, input);
        return encodeRpcOutputJsonWithLuthor<TodoDto>(
          output: output,
          method: 'todo.delete',
          toJson: (output) => output.toJson(),
          validateJson: $TodoDtoSchema.validate,
        );
      },
      metadata: metadataRegistry['todo.delete']!,
    ),
  ]);
}

RestRouteRegistry _$createAppModuleRestRouteRegistry() =>
    _$createAppModuleRestRouteRegistryFromContainer(
      _$createAppModuleContainer(),
    );

RestRouteRegistry dartOrpcCreateAppModuleRestRouteRegistry() =>
    _$createAppModuleRestRouteRegistry();

final ProcedureMetadataRegistry _$appModuleProcedureMetadata =
    ProcedureMetadataRegistry([
      const ProcedureMetadata(
        rpcMethod: 'todo.list',
        controllerNamespace: 'todo',
        methodName: 'list',
        path: RestProcedureMetadata(method: 'GET', path: '/todos'),
        outputTypeCode: 'TodoListDto',
        description: 'List every todo.',
        tags: ['todo'],
      ),
      const ProcedureMetadata(
        rpcMethod: 'todo.create',
        controllerNamespace: 'todo',
        methodName: 'create',
        path: RestProcedureMetadata(
          method: 'POST',
          path: '/todos',
          statusCode: 201,
        ),
        inputTypeCode: 'CreateTodoDto',
        outputTypeCode: 'TodoDto',
        description: 'Create a todo with a title of 1 to 200 characters.',
        tags: ['todo'],
        parameters: [
          ProcedureParameterMetadata(
            parameterName: 'input',
            wireName: 'input',
            source: ProcedureParameterSourceKind.body,
            typeCode: 'CreateTodoDto',
          ),
        ],
      ),
      const ProcedureMetadata(
        rpcMethod: 'todo.get',
        controllerNamespace: 'todo',
        methodName: 'get',
        path: RestProcedureMetadata(method: 'GET', path: '/todos/:id'),
        inputTypeCode: 'TodoIdDto',
        outputTypeCode: 'TodoDto',
        description: 'Find a todo by its id.',
        tags: ['todo'],
        parameters: [
          ProcedureParameterMetadata(
            parameterName: 'id',
            wireName: 'id',
            source: ProcedureParameterSourceKind.path,
            typeCode: 'String',
          ),
        ],
      ),
      const ProcedureMetadata(
        rpcMethod: 'todo.update',
        controllerNamespace: 'todo',
        methodName: 'update',
        path: RestProcedureMetadata(method: 'PATCH', path: '/todos/:id'),
        inputTypeCode: 'UpdateTodoDto',
        outputTypeCode: 'TodoDto',
        description: 'Change a todo\'s title, or mark it done.',
        tags: ['todo'],
        parameters: [
          ProcedureParameterMetadata(
            parameterName: 'id',
            wireName: 'id',
            source: ProcedureParameterSourceKind.path,
            typeCode: 'String',
          ),
          ProcedureParameterMetadata(
            parameterName: 'input',
            wireName: 'input',
            source: ProcedureParameterSourceKind.body,
            typeCode: 'UpdateTodoDto',
          ),
        ],
      ),
      const ProcedureMetadata(
        rpcMethod: 'todo.delete',
        controllerNamespace: 'todo',
        methodName: 'delete',
        path: RestProcedureMetadata(method: 'DELETE', path: '/todos/:id'),
        inputTypeCode: 'TodoIdDto',
        outputTypeCode: 'TodoDto',
        description: 'Delete a todo and return it.',
        tags: ['todo'],
        parameters: [
          ProcedureParameterMetadata(
            parameterName: 'id',
            wireName: 'id',
            source: ProcedureParameterSourceKind.path,
            typeCode: 'String',
          ),
        ],
      ),
    ]);

ProcedureMetadataRegistry _$createAppModuleProcedureMetadataRegistry() =>
    _$appModuleProcedureMetadata;

ProcedureMetadataRegistry dartOrpcCreateAppModuleProcedureMetadataRegistry() =>
    _$createAppModuleProcedureMetadataRegistry();

JsonObject _$createAppModuleOpenApiDocument({OpenApiDocumentOptions? options}) {
  final effectiveOptions = options ?? const OpenApiDocumentOptions();
  return createOpenApiDocument(
    title: effectiveOptions.title ?? 'App API',
    version: effectiveOptions.version,
    description: effectiveOptions.description,
    servers: effectiveOptions.servers,
    procedures: _$createAppModuleProcedureMetadataRegistry(),
    schemas: _$createAppModuleDtoSchemaRegistry(),
  );
}

JsonObject dartOrpcCreateAppModuleOpenApiDocument({
  OpenApiDocumentOptions? options,
}) => _$createAppModuleOpenApiDocument(options: options);

RpcHttpApp _$buildAppModuleRpcApp({
  OpenApiDocumentOptions? openApi,
  RpcHttpDocsOptions? docs,
  RpcHttpStaticOptions? staticAssets,
  RpcHttpHealthOptions? health,
  RpcHttpMetricsOptions? metrics,
  RpcWebSocketServerOptions? webSocket,
  RpcContextBindings bindings = const RpcContextBindings.empty(),
  RpcContextFactory? contextFactory,
  Duration sseHeartbeatInterval = const Duration(seconds: 15),
  bool sseFlushEachChunk = true,
  bool encodeJsonToBytes = true,
  int? maxConcurrentRequests,
  Duration? requestBodyIdleTimeout,
  RpcHttpServerOptions serverOptions = const RpcHttpServerOptions(),
  Iterable<RpcHttpMiddleware> middleware = const [],
  RpcObserver? observer,
}) {
  final effectiveOpenApi = openApi ?? const OpenApiDocumentOptions();
  final effectiveDocs = docs ?? const RpcHttpDocsOptions();
  final effectiveOpenApiTitle = effectiveOpenApi.title ?? 'App API';
  final effectiveOpenApiPath = effectiveDocs.openApiPath;
  final container = _$createAppModuleContainer();
  final procedures = _$createAppModuleProcedureRegistryFromContainer(container);
  final restRoutes = _$createAppModuleRestRouteRegistryFromContainer(container);
  return RpcHttpApp(
    procedures: procedures,
    restRoutes: restRoutes,
    onClose: container.dispose,
    openApiDocument: _$createAppModuleOpenApiDocument(
      options: effectiveOpenApi,
    ),
    openApiPath: effectiveOpenApiPath,
    docsHtml:
        effectiveDocs.html ??
        createScalarHtml(
          title: effectiveDocs.title ?? effectiveOpenApiTitle,
          openApiPath: effectiveOpenApiPath,
        ),
    docsPath: effectiveDocs.docsPath,
    docsBasicAuth: effectiveDocs.basicAuth,
    staticAssets: staticAssets,
    health: health,
    metrics: metrics,
    bindings: bindings,
    contextFactory: contextFactory,
    sseHeartbeatInterval: sseHeartbeatInterval,
    sseFlushEachChunk: sseFlushEachChunk,
    encodeJsonToBytes: encodeJsonToBytes,
    maxConcurrentRequests: maxConcurrentRequests,
    requestBodyIdleTimeout: requestBodyIdleTimeout,
    serverOptions: serverOptions,
    middleware: middleware,
    observer: observer,
    upgradeHandlers: [
      if (webSocket != null)
        RpcWebSocketUpgradeHandler(
          procedures: procedures,
          options: webSocket,
          observer: observer,
        ),
    ],
  );
}

RpcHttpApp dartOrpcBuildAppModuleRpcApp({
  OpenApiDocumentOptions? openApi,
  RpcHttpDocsOptions? docs,
  RpcHttpStaticOptions? staticAssets,
  RpcHttpHealthOptions? health,
  RpcHttpMetricsOptions? metrics,
  RpcWebSocketServerOptions? webSocket,
  RpcContextBindings bindings = const RpcContextBindings.empty(),
  RpcContextFactory? contextFactory,
  Duration sseHeartbeatInterval = const Duration(seconds: 15),
  bool sseFlushEachChunk = true,
  bool encodeJsonToBytes = true,
  int? maxConcurrentRequests,
  Duration? requestBodyIdleTimeout,
  RpcHttpServerOptions serverOptions = const RpcHttpServerOptions(),
  Iterable<RpcHttpMiddleware> middleware = const [],
  RpcObserver? observer,
}) => _$buildAppModuleRpcApp(
  openApi: openApi,
  docs: docs,
  staticAssets: staticAssets,
  health: health,
  metrics: metrics,
  webSocket: webSocket,
  bindings: bindings,
  contextFactory: contextFactory,
  sseHeartbeatInterval: sseHeartbeatInterval,
  sseFlushEachChunk: sseFlushEachChunk,
  encodeJsonToBytes: encodeJsonToBytes,
  maxConcurrentRequests: maxConcurrentRequests,
  requestBodyIdleTimeout: requestBodyIdleTimeout,
  serverOptions: serverOptions,
  middleware: middleware,
  observer: observer,
);

DtoSchemaRegistry _$createAppModuleLocalDtoSchemaRegistry() {
  return DtoSchemaRegistry(const []);
}

DtoSchemaRegistry dartOrpcCreateAppModuleLocalDtoSchemaRegistry() =>
    _$createAppModuleLocalDtoSchemaRegistry();

DtoSchemaRegistry _$createAppModuleDtoSchemaRegistry() {
  return DtoSchemaRegistry([
    ...dartOrpcCreateTodoModuleLocalDtoSchemaRegistry().schemas,
    ..._$createAppModuleLocalDtoSchemaRegistry().schemas,
  ]);
}

DtoSchemaRegistry dartOrpcCreateAppModuleDtoSchemaRegistry() =>
    _$createAppModuleDtoSchemaRegistry();

class AppClient {
  AppClient({required RpcClientTransports transports})
    : _transports = transports;

  final RpcClientTransports _transports;

  late final TodoClientRoot _todoModuleClient = TodoClientRoot(
    transports: _transports,
  );
  late final todo = _todoModuleClient.todo;
}

extension DartOrpcAppModuleGenerated on AppModule {
  RpcProcedureRegistry procedureRegistry() =>
      dartOrpcCreateAppModuleProcedureRegistry();
  RestRouteRegistry restRouteRegistry() =>
      dartOrpcCreateAppModuleRestRouteRegistry();
  ProcedureMetadataRegistry procedureMetadata() =>
      dartOrpcCreateAppModuleProcedureMetadataRegistry();
  DtoSchemaRegistry dtoSchemaRegistry() =>
      dartOrpcCreateAppModuleDtoSchemaRegistry();
  JsonObject openApiDocument({OpenApiDocumentOptions? options}) =>
      dartOrpcCreateAppModuleOpenApiDocument(options: options);
  RpcHttpApp buildRpcApp({
    OpenApiDocumentOptions? openApi,
    RpcHttpDocsOptions? docs,
    RpcHttpStaticOptions? staticAssets,
    RpcHttpHealthOptions? health,
    RpcHttpMetricsOptions? metrics,
    RpcWebSocketServerOptions? webSocket,
    RpcContextBindings bindings = const RpcContextBindings.empty(),
    RpcContextFactory? contextFactory,
    Duration sseHeartbeatInterval = const Duration(seconds: 15),
    bool sseFlushEachChunk = true,
    bool encodeJsonToBytes = true,
    int? maxConcurrentRequests,
    Duration? requestBodyIdleTimeout,
    RpcHttpServerOptions serverOptions = const RpcHttpServerOptions(),
    Iterable<RpcHttpMiddleware> middleware = const [],
    RpcObserver? observer,
  }) => dartOrpcBuildAppModuleRpcApp(
    openApi: openApi,
    docs: docs,
    staticAssets: staticAssets,
    health: health,
    metrics: metrics,
    webSocket: webSocket,
    bindings: bindings,
    contextFactory: contextFactory,
    sseHeartbeatInterval: sseHeartbeatInterval,
    sseFlushEachChunk: sseFlushEachChunk,
    encodeJsonToBytes: encodeJsonToBytes,
    maxConcurrentRequests: maxConcurrentRequests,
    requestBodyIdleTimeout: requestBodyIdleTimeout,
    serverOptions: serverOptions,
    middleware: middleware,
    observer: observer,
  );
  AppClient createClient({required RpcClientTransports transports}) =>
      AppClient(transports: transports);
}
