"""Conservative local Python dependency closure for reusable offline checks.

No imports are executed. Dynamic loading without a literal is deliberately a
fallback to the complete source pool. Board data files stay explicitly bound.
"""
import ast
from collections import OrderedDict
import hashlib
from pathlib import Path
import threading
from .discovery.bundle import read

# Disposable process-local projection, keyed by full bytes (never mtime/PID).
# No authority is persisted here. Eight closures keep at most 8192 path entries.
_closures = OrderedDict()
_lock = threading.Lock()


def source_closure(root, entry, candidates):
    root=Path(root);entry=Path(entry);candidates={Path(p) for p in candidates}
    if len(candidates)>1024:raise ValueError('Source dependency graph budget exceeded')
    signature=hashlib.sha256();contents={};total=0
    for path in sorted(candidates):
        value=read(path,2*1024**2);total+=len(value)
        if total>32*1024**2:raise ValueError('Source dependency bytes budget exceeded')
        contents[path]=value
        signature.update(str(path).encode()+b'\0'+hashlib.sha256(value).digest())
    key=(str(root),str(entry),signature.digest())
    with _lock:
        cached=_closures.get(key)
        if cached is not None:
            _closures.move_to_end(key)
            return set(cached)
    result=_source_closure(root,entry,candidates,contents)
    with _lock:
        _closures[key]=frozenset(result)
        _closures.move_to_end(key)
        while len(_closures)>8:_closures.popitem(last=False)
    return result


def _source_closure(root,entry,candidates,contents):
    root=Path(root);candidates={Path(p) for p in candidates}
    support=root/'devices/support';scripts=root/'scripts';board=Path(entry).parent
    roots={Path(entry),*(p for p in candidates if p.name in ('lab_checks.py','lab_dependencies.py','lab_adapters.py'))}
    selected=set();queue=list(roots)
    def modules(name,current=None,level=0):
        if level:
            base=current.parent
            for _ in range(level-1):base=base.parent
            bases=[base]
        elif name=='device_support' or name.startswith('device_support.'):
            name=name.removeprefix('device_support').lstrip('.');bases=[support]
        else:bases=[board,scripts,root]
        relative=Path(*name.split('.')) if name else Path('.')
        paths=set()
        for base in bases:
            path=base/relative
            for candidate in (path.with_suffix('.py'),path/'__init__.py'):
                if candidate in candidates:paths.add(candidate)
            # Package initializers execute on every regular import.
            for parent in path.parents:
                if not parent.is_relative_to(base):break
                if parent/'__init__.py' in candidates:paths.add(parent/'__init__.py')
        return paths
    while queue:
        path=queue.pop()
        if path in selected or path not in candidates:continue
        selected.add(path)
        try:tree=ast.parse(contents[path],filename=str(path))
        except (SyntaxError,UnicodeError):return candidates
        assignments={node.targets[0].id:node.value for node in tree.body if isinstance(node,ast.Assign)
                     and len(node.targets)==1 and isinstance(node.targets[0],ast.Name)}
        def literal_path(node,depth=0):
            if depth>8:return None
            if isinstance(node,ast.Constant) and isinstance(node.value,str):return node.value
            if isinstance(node,ast.Name):
                if node.id=='ROOT':return root
                if node.id=='__file__':return path
                if node.id in assignments:return literal_path(assignments[node.id],depth+1)
            if isinstance(node,ast.BinOp) and isinstance(node.op,ast.Div):
                left,right=literal_path(node.left,depth+1),literal_path(node.right,depth+1)
                if left is not None and right is not None:return Path(left)/right
            if isinstance(node,ast.Attribute) and node.attr=='parent':
                value=literal_path(node.value,depth+1)
                if value is not None:return Path(value).parent
            if isinstance(node,ast.Call):
                if isinstance(node.func,ast.Name) and node.func.id=='Path' and len(node.args)==1:return literal_path(node.args[0],depth+1)
                if isinstance(node.func,ast.Attribute) and node.func.attr=='resolve' and not node.args:return literal_path(node.func.value,depth+1)
            return None
        dependencies=set()
        for node in ast.walk(tree):
            if isinstance(node,ast.Import):
                for item in node.names:dependencies|=modules(item.name)
            elif isinstance(node,ast.ImportFrom):
                dependencies|=modules(node.module or '',path,node.level)
                for item in node.names:
                    if item.name!='*':dependencies|=modules('.'.join(filter(None,(node.module,item.name))),path,node.level)
            elif isinstance(node,ast.Constant) and isinstance(node.value,str) and node.value.endswith('.py'):
                dependencies.update(p for p in candidates if p.name==Path(node.value).name)
            elif isinstance(node,ast.Call):
                called=node.func.id if isinstance(node.func,ast.Name) else node.func.attr if isinstance(node.func,ast.Attribute) else ''
                if called in ('eval','exec'):return candidates
                if called in ('__import__','import_module','spec_from_file_location'):
                    argument=1 if called=='spec_from_file_location' else 0
                    if len(node.args)<=argument:return candidates
                    resolved=literal_path(node.args[argument])
                    if resolved is None:return candidates
                    if called=='spec_from_file_location':
                        source=Path(resolved)
                        if source not in candidates:return candidates
                        dependencies.add(source)
                    elif isinstance(resolved,str):dependencies|=modules(resolved)
                    else:return candidates
        queue.extend(dependencies-selected)
    return selected
