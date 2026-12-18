# tjex builtins, usable as a jq module (jq, jaq and gojq):
#
#   jq 'include "tjex"; expand("a")'
#
# tjex embeds this file and keeps a copy in ~/.local/share/tjex/tjex.jq.
# See the README for how to make it available to plain jq.

def is_iterable:
  type | in({"object":1, "array":1});

def expand($key; $prefix):
  if
    (($key | type) == "number" and type == "array")
    or (($key | type) == "string" and type == "object")
  then
    to_entries
    | map(if .key==$key and (.value | is_iterable)
          then (.value | to_entries | map(.key = "\($prefix).\(.key)"))
          else [.]
          end)
    | flatten(1)
    | map(.key = "\(.key)")
    | from_entries
  end;

def expand($key):
  expand($key; $key);

# Expand every child that is an array or object, one level deep, as expand
# does for a single key. Unchanged if no child is an array or object.
def expand_all:
  if is_iterable and ([.[] | select(is_iterable)] | length > 0)
  then
    to_entries
    | map(.key as $prefix
          | if .value | is_iterable
            then (.value | to_entries | map(.key = "\($prefix).\(.key)"))
            else [.]
            end)
    | flatten(1)
    | map(.key = "\(.key)")
    | from_entries
  end;

# Remove the key $k. Objects are rebuilt with with_entries, which keeps the
# order of the remaining keys (jaq's del can reorder them); arrays use del.
# null and arrays without index $k are returned unchanged, as jq's del does
# but jaq's del does not.
def delkey($k):
  if type == "object" then with_entries(select(.key != $k))
  elif type == "null" then .
  elif type == "array" and ($k | type) == "number"
       and ($k >= length or $k < -length) then .
  else del(.[$k])
  end;

# Transpose the data: .[r][c] becomes .[c][r]. The columns are the keys of the
# rows that are arrays or objects. Each new row has the type of the input;
# missing cells are null in arrays and omitted in objects. The result is an
# array if all column keys are indices, otherwise an object.
def transp:
  def _get($c):
    if ($c | type) == "number"
    then (if type == "array" then .[$c] else null end)
    else (if type == "object" then .[$c] else null end)
    end;
  def _has($c):
    if ($c | type) == "number"
    then (if type == "array" then $c < length else false end)
    else (if type == "object" then has($c) else false end)
    end;
  if is_iterable | not then . else
    . as $in
    | (reduce (.[] | select(is_iterable) | to_entries[] | .key) as $k
         ({seen: {}, keys: []};
          ($k | tojson) as $id
          | if .seen[$id] then . else .seen[$id] = true | .keys += [$k] end)
       | .keys) as $cols
    | if $cols == [] then (if type == "array" then [] else {} end)
      else
        [ $cols[] as $c
          | { key: $c,
              value: (if ($in | type) == "array"
                      then [$in[] | _get($c)]
                      else [$in | to_entries[] | select(.value | _has($c))
                            | {key, value: (.value | _get($c))}]
                           | from_entries
                      end) } ]
        | if ($cols | map(select(type != "number")) | length) == 0
          then map(.value)
          else map(.key |= tostring) | from_entries
          end
      end
  end;
