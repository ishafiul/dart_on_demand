// GENERATED CODE - DO NOT MODIFY BY HAND
// dart format width=80

// **************************************************************************
// RpcModuleGenerator
// **************************************************************************

// ignore_for_file: unnecessary_import

export 'package:orpc_todo/todo/todo_dtos.dart';
export 'package:orpc_todo/todo/todo_module.dart';

import 'package:dart_orpc/dart_orpc.dart';
import 'package:orpc_todo/todo/todo_controller.dart';
import 'package:orpc_todo/todo/todo_dtos.dart';
import 'package:orpc_todo/todo/todo_module.dart';
import 'package:orpc_todo/todo/todo_service.dart';

class _$TodoModuleContainer {
  _$TodoModuleContainer({
    required this.todoService,
    required this.todoController,
  });

  final TodoService todoService;

  final TodoController todoController;

  Future<void> dispose() => disposeRpcProviders([todoController, todoService]);
}

_$TodoModuleContainer _$createTodoModuleContainer() {
  final todoService = TodoService();

  final todoController = TodoController(todoService);

  return _$TodoModuleContainer(
    todoService: todoService,
    todoController: todoController,
  );
}

RpcProcedureRegistry _$createTodoModuleProcedureRegistryFromContainer(
  _$TodoModuleContainer container,
) {
  final metadataRegistry = _$todoModuleProcedureMetadata;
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

RpcProcedureRegistry _$createTodoModuleProcedureRegistry() =>
    _$createTodoModuleProcedureRegistryFromContainer(
      _$createTodoModuleContainer(),
    );

RpcProcedureRegistry dartOrpcCreateTodoModuleProcedureRegistry() =>
    _$createTodoModuleProcedureRegistry();

({RpcProcedureRegistry procedures, RestRouteRegistry restRoutes})
_$createTodoModuleRuntime() {
  final container = _$createTodoModuleContainer();
  return (
    procedures: _$createTodoModuleProcedureRegistryFromContainer(container),
    restRoutes: _$createTodoModuleRestRouteRegistryFromContainer(container),
  );
}

({RpcProcedureRegistry procedures, RestRouteRegistry restRoutes})
dartOrpcCreateTodoModuleRuntime() => _$createTodoModuleRuntime();

RestRouteRegistry _$createTodoModuleRestRouteRegistryFromContainer(
  _$TodoModuleContainer container,
) {
  final metadataRegistry = _$todoModuleProcedureMetadata;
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

RestRouteRegistry _$createTodoModuleRestRouteRegistry() =>
    _$createTodoModuleRestRouteRegistryFromContainer(
      _$createTodoModuleContainer(),
    );

RestRouteRegistry dartOrpcCreateTodoModuleRestRouteRegistry() =>
    _$createTodoModuleRestRouteRegistry();

final ProcedureMetadataRegistry _$todoModuleProcedureMetadata =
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

ProcedureMetadataRegistry _$createTodoModuleProcedureMetadataRegistry() =>
    _$todoModuleProcedureMetadata;

ProcedureMetadataRegistry dartOrpcCreateTodoModuleProcedureMetadataRegistry() =>
    _$createTodoModuleProcedureMetadataRegistry();

JsonObject _$createTodoModuleOpenApiDocument({
  OpenApiDocumentOptions? options,
}) {
  final effectiveOptions = options ?? const OpenApiDocumentOptions();
  return createOpenApiDocument(
    title: effectiveOptions.title ?? 'Todo API',
    version: effectiveOptions.version,
    description: effectiveOptions.description,
    servers: effectiveOptions.servers,
    procedures: _$createTodoModuleProcedureMetadataRegistry(),
    schemas: _$createTodoModuleDtoSchemaRegistry(),
  );
}

JsonObject dartOrpcCreateTodoModuleOpenApiDocument({
  OpenApiDocumentOptions? options,
}) => _$createTodoModuleOpenApiDocument(options: options);

RpcHttpApp _$buildTodoModuleRpcApp({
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
  final effectiveOpenApiTitle = effectiveOpenApi.title ?? 'Todo API';
  final effectiveOpenApiPath = effectiveDocs.openApiPath;
  final container = _$createTodoModuleContainer();
  final procedures = _$createTodoModuleProcedureRegistryFromContainer(
    container,
  );
  final restRoutes = _$createTodoModuleRestRouteRegistryFromContainer(
    container,
  );
  return RpcHttpApp(
    procedures: procedures,
    restRoutes: restRoutes,
    onClose: container.dispose,
    openApiDocument: _$createTodoModuleOpenApiDocument(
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

RpcHttpApp dartOrpcBuildTodoModuleRpcApp({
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
}) => _$buildTodoModuleRpcApp(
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

DtoSchemaRegistry _$createTodoModuleLocalDtoSchemaRegistry() {
  return DtoSchemaRegistry(const [
    DtoSchemaMetadata(
      name: 'CreateTodoDto',
      fields: [
        DtoFieldMetadata(
          wireName: 'title',
          type: DtoStringType(),
          constraints: DtoFieldConstraints(min: 1, max: 200),
        ),
      ],
      unknownKeys: DtoUnknownKeys.strict,
    ),
    DtoSchemaMetadata(
      name: 'TodoDto',
      fields: [
        DtoFieldMetadata(wireName: 'id', type: DtoStringType()),
        DtoFieldMetadata(wireName: 'title', type: DtoStringType()),
        DtoFieldMetadata(wireName: 'done', type: DtoBooleanType()),
      ],
    ),
    DtoSchemaMetadata(
      name: 'TodoIdDto',
      fields: [DtoFieldMetadata(wireName: 'id', type: DtoStringType())],
    ),
    DtoSchemaMetadata(
      name: 'TodoListDto',
      fields: [
        DtoFieldMetadata(
          wireName: 'items',
          type: DtoListType(DtoObjectType('TodoDto')),
        ),
      ],
    ),
    DtoSchemaMetadata(
      name: 'UpdateTodoDto',
      fields: [
        DtoFieldMetadata(wireName: 'id', type: DtoStringType()),
        DtoFieldMetadata(
          wireName: 'title',
          type: DtoStringType(),
          nullable: true,
          required: false,
          constraints: DtoFieldConstraints(min: 1, max: 200),
        ),
        DtoFieldMetadata(
          wireName: 'done',
          type: DtoBooleanType(),
          nullable: true,
          required: false,
        ),
      ],
    ),
  ]);
}

DtoSchemaRegistry dartOrpcCreateTodoModuleLocalDtoSchemaRegistry() =>
    _$createTodoModuleLocalDtoSchemaRegistry();

DtoSchemaRegistry _$createTodoModuleDtoSchemaRegistry() {
  return DtoSchemaRegistry([
    ..._$createTodoModuleLocalDtoSchemaRegistry().schemas,
  ]);
}

DtoSchemaRegistry dartOrpcCreateTodoModuleDtoSchemaRegistry() =>
    _$createTodoModuleDtoSchemaRegistry();

class TodoClientRoot {
  TodoClientRoot({required RpcClientTransports transports})
    : _transports = transports;

  final RpcClientTransports _transports;

  late final todo = TodoClient(_transports);
}

class TodoClient {
  TodoClient(this._transports);

  final RpcClientTransports _transports;

  Future<TodoListDto> list() {
    return RpcCaller(_transports.requireUnary('todo.list')).call<TodoListDto>(
      method: 'todo.list',
      options: null,
      decode: (json) => TodoListDto.fromJson(
        Map<String, dynamic>.from(
          expectJsonObject(json, context: 'RPC response for "todo.list"'),
        ),
      ),
    );
  }

  Future<TodoDto> create(CreateTodoDto input) {
    return RpcCaller(_transports.requireUnary('todo.create')).call<TodoDto>(
      method: 'todo.create',
      input: input.toJson(),
      options: null,
      decode: (json) => TodoDto.fromJson(
        Map<String, dynamic>.from(
          expectJsonObject(json, context: 'RPC response for "todo.create"'),
        ),
      ),
    );
  }

  Future<TodoDto> get(TodoIdDto input) {
    return RpcCaller(_transports.requireUnary('todo.get')).call<TodoDto>(
      method: 'todo.get',
      input: input.toJson(),
      options: null,
      decode: (json) => TodoDto.fromJson(
        Map<String, dynamic>.from(
          expectJsonObject(json, context: 'RPC response for "todo.get"'),
        ),
      ),
    );
  }

  Future<TodoDto> update(UpdateTodoDto input) {
    return RpcCaller(_transports.requireUnary('todo.update')).call<TodoDto>(
      method: 'todo.update',
      input: input.toJson(),
      options: null,
      decode: (json) => TodoDto.fromJson(
        Map<String, dynamic>.from(
          expectJsonObject(json, context: 'RPC response for "todo.update"'),
        ),
      ),
    );
  }

  Future<TodoDto> delete(TodoIdDto input) {
    return RpcCaller(_transports.requireUnary('todo.delete')).call<TodoDto>(
      method: 'todo.delete',
      input: input.toJson(),
      options: null,
      decode: (json) => TodoDto.fromJson(
        Map<String, dynamic>.from(
          expectJsonObject(json, context: 'RPC response for "todo.delete"'),
        ),
      ),
    );
  }
}

extension DartOrpcTodoModuleGenerated on TodoModule {
  RpcProcedureRegistry procedureRegistry() =>
      dartOrpcCreateTodoModuleProcedureRegistry();
  RestRouteRegistry restRouteRegistry() =>
      dartOrpcCreateTodoModuleRestRouteRegistry();
  ProcedureMetadataRegistry procedureMetadata() =>
      dartOrpcCreateTodoModuleProcedureMetadataRegistry();
  DtoSchemaRegistry dtoSchemaRegistry() =>
      dartOrpcCreateTodoModuleDtoSchemaRegistry();
  JsonObject openApiDocument({OpenApiDocumentOptions? options}) =>
      dartOrpcCreateTodoModuleOpenApiDocument(options: options);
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
  }) => dartOrpcBuildTodoModuleRpcApp(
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
  TodoClientRoot createClient({required RpcClientTransports transports}) =>
      TodoClientRoot(transports: transports);
}
