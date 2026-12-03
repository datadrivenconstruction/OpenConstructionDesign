# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
from h import *
p=P('t2')
p.call('create_elements',dict(title='Ceiling',cat='ceiling',items=[dict(level=1,outer=[[0,0],[16,0],[16,20],[0,20]],height=2.6)]),show=300)
for nm,kind,c,to in (('Supply','supply_air','Supply',[2,3,4,5,6,7]),('Extract','exhaust_air','Return',[8,9,10])):
    for port in (c,):
        r=p.call('route_mep',dict(title=nm,kind=kind,level=1,system=nm+' air',shape='rect',friction_pa_m=1.0,insulation_mm=30,plenum=[2.65,2.95],**{'from':{'port':f'comp:1/{port}'}},to=[f'comp:{i}/Air' for i in to]),show=1500)
r=p.call('route_mep',dict(title='Extract via return',kind='return_air',level=1,system='Extract air',shape='rect',friction_pa_m=1.0,**{'from':{'port':'comp:1/Return'}},to=[f'comp:{i}/Air' for i in (8,9,10)]),show=1500)
r=p.call('route_mep',dict(title='Outdoor air',kind='supply_air',level=1,system='Outdoor air',**{'from':{'port':'comp:1/Outdoor'}}),show=400)
