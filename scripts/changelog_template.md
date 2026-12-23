{% if version.tag -%}
## [{{ version.tag | trim_start_matches(pat="v") }}] - {{ date | date(format="%Y-%m-%d") }}
{% else -%}
## Unreleased
{% endif -%}
{% for type, typed_commits in commits | sort(attribute="type") | group_by(attribute="type") -%}
### {{ type }}
{% for scope, scoped_commits in typed_commits | group_by(attribute="scope") -%}
{% for commit in scoped_commits | sort(attribute="scope") -%}
- **({{ scope }})** {{ commit.summary }}
{% endfor -%}
{% endfor -%}
{% for commit in typed_commits | unscoped -%}
- {{ commit.summary }}
{% endfor -%}
{% endfor -%}
